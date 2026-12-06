//! `struct NewUser = User omit(id) derives Json`: structs whose fields are
//! copied from another struct (SPEC §4, derived structs).
//!
//! The parser cannot copy the fields, as the source may be in another file
//! or package. Once every package is loaded, [`resolve`] turns each derived
//! struct into an ordinary one: it copies the fields the rule keeps, in the
//! source's order, with the source's type arguments put in and, for
//! `partial`, each type made an `Option`. Then it writes what the struct
//! asks for: `NewUser.from(source)`, which narrows a `User`, and the impls of
//! its own `derives` clause. From then on the compiler sees an ordinary
//! struct.

use crate::ast::{Derivation, Field, Item, Selection, StructDecl, TypeExpr};
use crate::error::CompileError;
use std::collections::{HashMap, HashSet};

/// Resolves every derived struct of a loaded program, whose items packages
/// have qualified already (see `crate::package`).
pub fn resolve(items: &mut Vec<Item>) -> Result<(), CompileError> {
    if !items
        .iter()
        .any(|i| matches!(i, Item::Struct(s) if s.derivation.is_some()))
    {
        return Ok(());
    }
    let mut types = HashMap::new();
    let mut capabilities = HashSet::new();
    for (k, item) in items.iter().enumerate() {
        match item {
            Item::Struct(s) => {
                types.entry(s.name.clone()).or_insert(k);
            }
            Item::Enum(e) => {
                types.entry(e.name.clone()).or_insert(k);
            }
            Item::Capability(c) => {
                capabilities.insert(c.name.clone());
            }
            _ => {}
        }
    }
    let mut r = Resolver {
        items,
        types,
        capabilities,
        written: HashMap::new(),
    };
    for k in 0..r.items.len() {
        r.resolve(k, &mut Vec::new())?;
    }
    let mut written = std::mem::take(&mut r.written);
    let old = std::mem::take(r.items);
    for (k, item) in old.into_iter().enumerate() {
        r.items.push(item);
        r.items.extend(written.remove(&k).unwrap_or_default());
    }
    Ok(())
}

struct Resolver<'a> {
    items: &'a mut Vec<Item>,
    /// Each struct and enum, by its name: the item's index.
    types: HashMap<String, usize>,
    /// The names of the program's own capabilities.
    capabilities: HashSet<String>,
    /// What each derived struct's item is followed by: its `from` and its
    /// derived impls.
    written: HashMap<usize, Vec<Item>>,
}

/// A struct or an enum as a name in package `pkg` means it (the way
/// `typeck::find` looks up items).
fn find<'m, V>(map: &'m HashMap<String, V>, pkg: &str, name: &str) -> Option<&'m V> {
    if !pkg.is_empty() && !name.contains('.') {
        for sep in ['.', ':'] {
            if let Some(v) = map.get(&format!("{pkg}{sep}{name}")) {
                return Some(v);
            }
        }
    }
    map.get(name)
}

/// The name a package's item has in its own source: `Item` for `path.Item`.
fn own_name<'n>(name: &'n str, package: &str) -> &'n str {
    if package.is_empty() {
        name
    } else {
        name.get(package.len() + 1..).unwrap_or(name)
    }
}

impl Resolver<'_> {
    fn derived(&self, k: usize) -> Option<(&StructDecl, &Derivation)> {
        match &self.items[k] {
            Item::Struct(s) => s.derivation.as_ref().map(|d| (s, d)),
            _ => None,
        }
    }

    /// Resolves item `k`, if it is a derived struct, after the struct it is
    /// derived from. `chain` holds the derived structs being resolved, to
    /// find a cycle.
    fn resolve(&mut self, k: usize, chain: &mut Vec<usize>) -> Result<(), CompileError> {
        let Some((s, d)) = self.derived(k) else {
            return Ok(());
        };
        let TypeExpr::Named(source, args, source_span) = d.source.clone() else {
            unreachable!("the parser writes a named type")
        };
        let (name, package) = (s.name.clone(), s.package.clone());
        let Some(&from) = find(&self.types, &package, &source) else {
            let why = match source.rsplit_once('.') {
                Some((path, item)) if self.types.contains_key(&format!("{path}:{item}")) => {
                    format!(" ('{item}' is not `pub` in the package {path:?})")
                }
                _ => String::new(),
            };
            return Err(CompileError::new(
                source_span,
                format!(
                    "'{source}' is not a struct of this program or of a package it imports, so '{}' cannot be derived from it{why}",
                    own_name(&name, &package)
                ),
            ));
        };
        let Item::Struct(_) = &self.items[from] else {
            return Err(CompileError::new(
                source_span,
                format!("'{source}' is an enum: a struct is derived only from a struct"),
            ));
        };
        if self.derived(from).is_some() {
            chain.push(k);
            if let Some(at) = chain.iter().position(|&c| c == from) {
                let mut names: Vec<&str> =
                    chain[at..].iter().map(|&c| self.struct_name(c)).collect();
                names.push(self.struct_name(from));
                let Item::Struct(first) = &self.items[from] else {
                    unreachable!("a struct")
                };
                return Err(CompileError::new(
                    first.span,
                    format!(
                        "'{}' is derived from itself: {}",
                        self.struct_name(from),
                        names.join(" = ")
                    ),
                ));
            }
            self.resolve(from, chain)?;
            chain.pop();
        }
        let (Some((s, d)), Item::Struct(src)) = (self.derived(k), &self.items[from]) else {
            unreachable!("a derived struct and a struct")
        };
        let own = own_name(&s.name, &s.package).to_string();
        if src.generics.len() != args.len() {
            return Err(CompileError::new(
                source_span,
                format!(
                    "type '{source}' takes {} type argument(s), but {} were given",
                    src.generics.len(),
                    args.len()
                ),
            ));
        }
        let foreign = src.package != s.package;
        if foreign
            && src
                .attrs
                .iter()
                .any(|a| a.name == crate::parser::OPAQUE_ATTR)
        {
            return Err(CompileError::new(
                source_span,
                format!(
                    "'{source}' is opaque: its fields are hidden outside its package {:?}, so no struct can be derived from it there",
                    src.package
                ),
            ));
        }
        let named = match &d.selection {
            Selection::All => &[][..],
            Selection::Omit(names) | Selection::Pick(names) => names.as_slice(),
        };
        for (field, at) in named {
            if !src.fields.iter().any(|f| f.name == *field) {
                return Err(CompileError::new(
                    *at,
                    format!("'{source}' has no field '{field}'"),
                ));
            }
        }
        let kept: Vec<&Field> = src
            .fields
            .iter()
            .filter(|f| match &d.selection {
                Selection::All => true,
                Selection::Omit(names) => !names.iter().any(|(n, _)| *n == f.name),
                Selection::Pick(names) => names.iter().any(|(n, _)| *n == f.name),
            })
            .collect();
        if kept.is_empty() {
            return Err(CompileError::new(
                s.span,
                format!(
                    "'{own}' would have no fields: a derived struct keeps at least one field of '{source}'"
                ),
            ));
        }
        if foreign
            && let Some(f) = kept.iter().find(|f| {
                f.attrs
                    .iter()
                    .any(|a| a.name == crate::parser::PRIVATE_ATTR)
            })
        {
            let hidden = format!(
                "a private field of '{source}', hidden outside its package {:?}",
                src.package
            );
            return Err(match &d.selection {
                Selection::Pick(names) => {
                    let at = names
                        .iter()
                        .find(|(n, _)| *n == f.name)
                        .map_or(s.span, |(_, at)| *at);
                    CompileError::new(at, format!("'{}' is {hidden}", f.name))
                }
                _ => CompileError::new(
                    s.span,
                    format!(
                        "'{own}' would keep '{}', {hidden}; leave it out with `omit({})`",
                        f.name, f.name
                    ),
                ),
            });
        }
        // Which fields `partial` made an `Option`.
        let mut wrapped = Vec::new();
        let fields: Vec<Field> = kept
            .iter()
            .map(|f| {
                let mut ty = if foreign {
                    self.qualified(&f.ty, &src.package, &src.generics)
                } else {
                    f.ty.clone()
                };
                ty = substitute(&ty, &src.generics, &args);
                let wrap = d.partial && !is_option(&ty);
                if wrap {
                    let span = ty.span();
                    ty = TypeExpr::Named("Option".to_string(), vec![ty], span);
                }
                wrapped.push(wrap);
                Field {
                    name: f.name.clone(),
                    ty,
                    attrs: f.attrs.clone(),
                    span: f.span,
                }
            })
            .collect();
        let source_ty = d.source.clone();
        let Item::Struct(s) = &mut self.items[k] else {
            unreachable!("a struct")
        };
        s.fields = fields;
        s.derivation = None;
        let mut local = s.clone();
        local.name = own;
        let mut written = narrowing(&local, &source_ty, &wrapped)?;
        let json = HashMap::from([("json".to_string(), "std/json".to_string())]);
        written.extend(crate::derive::for_struct(&local, &json)?);
        if !s.package.is_empty() {
            for item in &mut written {
                crate::package::qualify(item, &s.package);
            }
        }
        self.written.insert(k, written);
        Ok(())
    }

    fn struct_name(&self, k: usize) -> &str {
        match &self.items[k] {
            Item::Struct(s) => &s.name,
            _ => "",
        }
    }

    /// A field's type, written in the package `pkg`, as another package
    /// names the same type: `Token` is `pkg.Token` (or `pkg:Token`, which
    /// only the compiler writes, for a type that is not `pub`). The source's
    /// type parameters `params` stay as they are.
    fn qualified(&self, t: &TypeExpr, pkg: &str, params: &[String]) -> TypeExpr {
        let name = |n: &str, known: &dyn Fn(&str) -> bool| -> String {
            if n.contains('.') {
                return n.to_string();
            }
            ['.', ':']
                .iter()
                .map(|sep| format!("{pkg}{sep}{n}"))
                .find(|q| known(q))
                .unwrap_or_else(|| n.to_string())
        };
        match t {
            TypeExpr::Named(n, args, span) => {
                let n = if args.is_empty() && params.contains(n) {
                    n.clone()
                } else {
                    name(n, &|q| self.types.contains_key(q))
                };
                let args = args
                    .iter()
                    .map(|a| self.qualified(a, pkg, params))
                    .collect();
                TypeExpr::Named(n, args, *span)
            }
            TypeExpr::Unit(s) => TypeExpr::Unit(*s),
            TypeExpr::Fn {
                params: ps,
                ret,
                effects,
                span,
            } => TypeExpr::Fn {
                params: ps.iter().map(|p| self.qualified(p, pkg, params)).collect(),
                ret: ret
                    .as_ref()
                    .map(|r| Box::new(self.qualified(r, pkg, params))),
                effects: effects
                    .iter()
                    .map(|(e, s)| (name(e, &|q| self.capabilities.contains(q)), *s))
                    .collect(),
                span: *span,
            },
        }
    }
}

/// Whether a type is written `Option[...]`.
fn is_option(t: &TypeExpr) -> bool {
    matches!(t, TypeExpr::Named(n, _, _) if n == "Option")
}

/// `t` with each of the type parameters `params` replaced by its argument.
fn substitute(t: &TypeExpr, params: &[String], args: &[TypeExpr]) -> TypeExpr {
    match t {
        TypeExpr::Named(n, a, span) => {
            if a.is_empty()
                && let Some(i) = params.iter().position(|p| p == n)
            {
                return args[i].clone();
            }
            TypeExpr::Named(
                n.clone(),
                a.iter().map(|x| substitute(x, params, args)).collect(),
                *span,
            )
        }
        TypeExpr::Unit(s) => TypeExpr::Unit(*s),
        TypeExpr::Fn {
            params: ps,
            ret,
            effects,
            span,
        } => TypeExpr::Fn {
            params: ps.iter().map(|p| substitute(p, params, args)).collect(),
            ret: ret.as_ref().map(|r| Box::new(substitute(r, params, args))),
            effects: effects.clone(),
            span: *span,
        },
    }
}

/// `impl NewUser { fn from(source: User) -> NewUser = NewUser { ... } }`:
/// copies the fields `s` keeps from a value of the struct it is derived
/// from, `source`, in `Some` where `wrapped` says `partial` made the field
/// an `Option`. Every span is the struct's.
fn narrowing(
    s: &StructDecl,
    source: &TypeExpr,
    wrapped: &[bool],
) -> Result<Vec<Item>, CompileError> {
    let (params, ty) = if s.generics.is_empty() {
        (String::new(), s.name.clone())
    } else {
        let g = s.generics.join(", ");
        (format!("[{g}]"), format!("{}[{g}]", s.name))
    };
    let values: Vec<String> = s
        .fields
        .iter()
        .zip(wrapped)
        .map(|(f, &wrap)| {
            if wrap {
                format!("{}: Some(source.{})", f.name, f.name)
            } else {
                format!("{}: source.{}", f.name, f.name)
            }
        })
        .collect();
    let src = format!(
        "impl{params} {ty} {{\n  fn from(source: Self) -> Self = {} {{ {} }}\n}}\n",
        s.name,
        values.join(", ")
    );
    let internal = |e: CompileError| {
        CompileError::new(
            s.span,
            format!("internal error deriving: {} in\n{src}", e.message),
        )
    };
    let mut tokens = crate::lexer::lex(&src).map_err(internal)?;
    for t in &mut tokens {
        t.span = s.span;
    }
    let mut items = crate::parser::parse(tokens, &src).map_err(internal)?.items;
    for item in &mut items {
        if let Item::Fn(f) = item {
            f.params[0].ty = source.clone();
        }
    }
    Ok(items)
}
