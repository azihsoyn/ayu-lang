//! `struct NewUser = User omit(id) derives Json` and `struct OrderLine =
//! Order pick(id, total) + User pick(id as user_id)`: structs whose fields
//! are copied from other structs (SPEC §4, derived structs).
//!
//! The parser cannot copy the fields, as a source may be in another file or
//! package. Once every package is loaded, [`resolve`] turns each derived
//! struct into an ordinary one: it copies the fields each part's rule keeps,
//! part by part and each in its source's order, renamed where `pick` says,
//! with the source's type arguments put in and, for `partial`, each type made
//! an `Option`. Two fields of one name are an error. Then it writes what the
//! struct asks for: `NewUser.from(source)`, which narrows a `User` (or, with
//! several parts, `OrderLine.from(order, user)`, one value of each), and the
//! impls of its own `derives` clause. From then on the compiler sees an
//! ordinary struct.

use crate::ast::{
    Attribute, Derivation, DerivedPart, Field, Item, Picked, Selection, StructDecl, TypeExpr,
};
use crate::error::CompileError;
use crate::error::Span;
use std::collections::{HashMap, HashSet};

/// Resolves every derived struct of a loaded program (and checks the names of
/// its databases, which takes the whole program too), whose items packages
/// have qualified already (see `crate::package`).
pub fn resolve(items: &mut Vec<Item>) -> Result<(), CompileError> {
    crate::derive::check_databases(items)?;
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
        tables: HashMap::new(),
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
    /// The tables the fields of each derived struct resolved so far come from.
    tables: HashMap<usize, Tables>,
}

/// The tables a struct's fields come from: those that derive `Table`, through
/// the derived structs between.
#[derive(Clone, Default)]
struct Tables {
    /// Each table's item, and whether `partial` made its fields `Option`s, as
    /// those of a left join are.
    parts: Vec<(usize, bool)>,
    /// For each field of the struct, its part here and its name in the table.
    from: Vec<(usize, String)>,
}

/// The derived struct being resolved, as its parts see it.
struct Target {
    /// Its name in its own source.
    own: String,
    package: String,
    span: Span,
    partial: bool,
    /// Whether it has more than one part.
    several: bool,
}

/// Where a field of a derived struct comes from.
struct Origin {
    /// The index of its part.
    part: usize,
    /// The source's field, which `pick(f as g)` may have renamed.
    field: String,
    /// Whether `partial` made it an `Option`.
    wrapped: bool,
}

/// A part's source, which the parser writes as a named type: its name, its
/// type arguments and where it is.
fn named(t: &TypeExpr) -> (&str, &[TypeExpr], Span) {
    match t {
        TypeExpr::Named(n, args, span) => (n, args, *span),
        _ => unreachable!("the parser writes a named type"),
    }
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

    /// Resolves item `k`, if it is a derived struct, after the structs it is
    /// derived from. `chain` holds the derived structs being resolved, to
    /// find a cycle.
    fn resolve(&mut self, k: usize, chain: &mut Vec<usize>) -> Result<(), CompileError> {
        let Some((s, d)) = self.derived(k) else {
            return Ok(());
        };
        let d = d.clone();
        let target = Target {
            own: own_name(&s.name, &s.package).to_string(),
            package: s.package.clone(),
            span: s.span,
            partial: d.partial,
            several: d.parts.len() > 1,
        };
        // Each part's source: its item's index.
        let mut froms = Vec::new();
        chain.push(k);
        for part in &d.parts {
            let (source, _, source_span) = named(&part.source);
            let from = self.source(source, source_span, &target)?;
            if self.derived(from).is_some() {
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
            }
            froms.push(from);
        }
        chain.pop();
        let mut fields: Vec<Field> = Vec::new();
        let mut origins: Vec<Origin> = Vec::new();
        for (index, (part, &from)) in d.parts.iter().zip(&froms).enumerate() {
            for (field, origin, at) in self.copy(index, part, from, &target)? {
                if let Some(o) = fields.iter().position(|f| f.name == field.name) {
                    let first = &origins[o];
                    return Err(CompileError::new(
                        at,
                        format!(
                            "'{}' would have two fields named '{}': '{}.{}' and '{}.{}'; rename one with `pick({} as ...)`",
                            target.own,
                            field.name,
                            named(&d.parts[first.part].source).0,
                            first.field,
                            named(&part.source).0,
                            origin.field,
                            origin.field
                        ),
                    ));
                }
                fields.push(field);
                origins.push(origin);
            }
        }
        let sources: Vec<TypeExpr> = d.parts.iter().map(|p| p.source.clone()).collect();
        let tables = self.tables_of(&froms, &fields, &origins, d.partial);
        let parts = tables
            .as_ref()
            .and_then(|t| self.row_parts(t, &target.package));
        let Item::Struct(s) = &mut self.items[k] else {
            unreachable!("a struct")
        };
        s.fields = fields;
        s.derivation = None;
        let mut local = s.clone();
        local.name = target.own;
        let mut written = narrowing(&local, &sources, &origins)?;
        let packages = HashMap::from([
            ("json".to_string(), "std/json".to_string()),
            ("db".to_string(), "std/db".to_string()),
        ]);
        written.extend(crate::derive::for_struct(&local, &packages)?);
        // (A struct that is a table itself is read from that table.)
        let table = local.derives.iter().any(|(n, _)| n == "Table");
        if let (false, Some(parts), Some(t)) = (table, &parts, &tables) {
            let from: Vec<(usize, &str)> = t.from.iter().map(|(p, f)| (*p, f.as_str())).collect();
            written.extend(crate::derive::row_of(&local, parts, &from)?);
        }
        if !s.package.is_empty() {
            for item in &mut written {
                crate::package::qualify(item, &s.package);
            }
        }
        self.written.insert(k, written);
        if let Some(t) = tables {
            self.tables.insert(k, t);
        }
        Ok(())
    }

    /// Whether item `k` is a struct that derives `Table`.
    fn is_table(&self, k: usize) -> bool {
        matches!(&self.items[k], Item::Struct(s) if s.derives.iter().any(|(n, _)| n == "Table"))
    }

    /// The tables the fields of a derived struct come from, its parts being
    /// the items `froms`; `None` if a part is of no table.
    fn tables_of(
        &self,
        froms: &[usize],
        fields: &[Field],
        origins: &[Origin],
        partial: bool,
    ) -> Option<Tables> {
        let mut out = Tables::default();
        // For each part, where its tables start, and its fields' names in them.
        let mut starts = Vec::new();
        for &from in froms {
            starts.push(out.parts.len());
            if self.is_table(from) {
                out.parts.push((from, partial));
            } else {
                let of = self.tables.get(&from)?;
                out.parts
                    .extend(of.parts.iter().map(|(t, left)| (*t, *left || partial)));
            }
        }
        for (_, origin) in fields.iter().zip(origins) {
            let from = froms[origin.part];
            let start = starts[origin.part];
            if self.is_table(from) {
                out.from.push((start, origin.field.clone()));
            } else {
                let Item::Struct(source) = &self.items[from] else {
                    return None;
                };
                let at = source.fields.iter().position(|f| f.name == origin.field)?;
                let (part, name) = &self.tables[&from].from[at];
                out.from.push((start + part, name.clone()));
            }
        }
        Some(out)
    }

    /// The structs of the columns of `of`, as package `pkg` names them; `None`
    /// if one is private to another package.
    fn row_parts(&self, of: &Tables, pkg: &str) -> Option<Vec<crate::derive::RowPart>> {
        let alone = of.parts.len() == 1;
        of.parts
            .iter()
            .map(|&(k, left)| {
                let Item::Struct(s) = &self.items[k] else {
                    return None;
                };
                let name = if s.package == pkg {
                    own_name(&s.name, &s.package)
                } else if s.public {
                    &s.name
                } else {
                    return None;
                };
                Some(crate::derive::RowPart {
                    columns: crate::derive::columns_name(name),
                    // (One table is not joined to anything.)
                    left: left && !alone,
                })
            })
            .collect()
    }

    /// The struct a part names as its source, `source`: its item's index.
    fn source(&self, source: &str, at: Span, target: &Target) -> Result<usize, CompileError> {
        let Some(&from) = find(&self.types, &target.package, source) else {
            let why = match source.rsplit_once('.') {
                Some((path, item)) if self.types.contains_key(&format!("{path}:{item}")) => {
                    format!(" ('{item}' is not `pub` in the package {path:?})")
                }
                _ => String::new(),
            };
            return Err(CompileError::new(
                at,
                format!(
                    "'{source}' is not a struct of this program or of a package it imports, so '{}' cannot be derived from it{why}",
                    target.own
                ),
            ));
        };
        let Item::Struct(_) = &self.items[from] else {
            return Err(CompileError::new(
                at,
                format!("'{source}' is an enum: a struct is derived only from a struct"),
            ));
        };
        Ok(from)
    }

    /// The fields part `index` of the derived struct `target` copies from
    /// its source, item `from` (resolved already), in the source's order:
    /// each with where it comes from, and where to point if its name is
    /// taken.
    fn copy(
        &self,
        index: usize,
        part: &DerivedPart,
        from: usize,
        target: &Target,
    ) -> Result<Vec<(Field, Origin, Span)>, CompileError> {
        let (source, args, source_span) = named(&part.source);
        let own = &target.own;
        let Item::Struct(src) = &self.items[from] else {
            unreachable!("a struct")
        };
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
        let foreign = src.package != target.package;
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
        let named: Vec<(&str, Span)> = match &part.selection {
            Selection::All => Vec::new(),
            Selection::Omit(names) => names.iter().map(|(n, at)| (n.as_str(), *at)).collect(),
            Selection::Pick(names) => names.iter().map(|p| (p.name.as_str(), p.span)).collect(),
        };
        for (field, at) in named {
            if !src.fields.iter().any(|f| f.name == field) {
                return Err(CompileError::new(
                    at,
                    format!("'{source}' has no field '{field}'"),
                ));
            }
        }
        // Each field kept, with what `pick` says of it.
        let kept: Vec<(&Field, Option<&Picked>)> = src
            .fields
            .iter()
            .filter_map(|f| match &part.selection {
                Selection::All => Some((f, None)),
                Selection::Omit(names) => {
                    (!names.iter().any(|(n, _)| *n == f.name)).then_some((f, None))
                }
                Selection::Pick(names) => names
                    .iter()
                    .find(|p| p.name == f.name)
                    .map(|p| (f, Some(p))),
            })
            .collect();
        if kept.is_empty() {
            return Err(if target.several {
                CompileError::new(
                    source_span,
                    format!(
                        "'{own}' would keep no field of '{source}': each part of a derived struct keeps at least one"
                    ),
                )
            } else {
                CompileError::new(
                    target.span,
                    format!(
                        "'{own}' would have no fields: a derived struct keeps at least one field of '{source}'"
                    ),
                )
            });
        }
        if foreign
            && let Some((f, picked)) = kept.iter().find(|(f, _)| {
                f.attrs
                    .iter()
                    .any(|a| a.name == crate::parser::PRIVATE_ATTR)
            })
        {
            let hidden = format!(
                "a private field of '{source}', hidden outside its package {:?}",
                src.package
            );
            return Err(match picked {
                Some(p) => CompileError::new(p.span, format!("'{}' is {hidden}", f.name)),
                None => CompileError::new(
                    target.span,
                    format!(
                        "'{own}' would keep '{}', {hidden}; leave it out with `omit({})`",
                        f.name, f.name
                    ),
                ),
            });
        }
        Ok(kept
            .into_iter()
            .map(|(f, picked)| {
                let mut ty = if foreign {
                    self.qualified(&f.ty, &src.package, &src.generics)
                } else {
                    f.ty.clone()
                };
                ty = substitute(&ty, &src.generics, args);
                let wrapped = target.partial && !is_option(&ty);
                if wrapped {
                    let span = ty.span();
                    ty = TypeExpr::Named("Option".to_string(), vec![ty], span);
                }
                let (name, attrs) = match picked.and_then(|p| p.rename.as_ref()) {
                    Some((to, _)) => (to.clone(), renamed(&f.attrs)),
                    None => (f.name.clone(), f.attrs.clone()),
                };
                let field = Field {
                    name,
                    ty,
                    attrs,
                    span: f.span,
                };
                let origin = Origin {
                    part: index,
                    field: f.name.clone(),
                    wrapped,
                };
                (field, origin, picked.map_or(source_span, |p| p.span))
            })
            .collect())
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

/// A field's attributes, copied to a field `pick(f as g)` renames: without
/// the `name: "..."` of its `@json` and its `@column`, as the new name is the point. The
/// derived struct's own `@json(names: ...)` applies to it as to any field.
fn renamed(attrs: &[Attribute]) -> Vec<Attribute> {
    attrs
        .iter()
        .filter_map(|a| {
            if a.name == "column" {
                return None;
            }
            if a.name != "json" {
                return Some(a.clone());
            }
            let args: Vec<_> = a
                .args
                .iter()
                .filter(|x| x.name != "name")
                .cloned()
                .collect();
            (!args.is_empty()).then(|| Attribute { args, ..a.clone() })
        })
        .collect()
}

/// `impl NewUser { pub fn from(source: User) -> NewUser = NewUser { ... } }`:
/// copies the fields of `s` from a value of each struct it is derived from,
/// `sources`, as `origins` says, in `Some` where `partial` made the field an
/// `Option`. With one source the parameter is `source`; with several,
/// `source1`, `source2`, and so on. Every span is the struct's.
fn narrowing(
    s: &StructDecl,
    sources: &[TypeExpr],
    origins: &[Origin],
) -> Result<Vec<Item>, CompileError> {
    let (params, ty) = if s.generics.is_empty() {
        (String::new(), s.name.clone())
    } else {
        let g = s.generics.join(", ");
        (format!("[{g}]"), format!("{}[{g}]", s.name))
    };
    let param = |part: usize| {
        if sources.len() == 1 {
            "source".to_string()
        } else {
            format!("source{}", part + 1)
        }
    };
    let values: Vec<String> = s
        .fields
        .iter()
        .zip(origins)
        .map(|(f, o)| {
            let value = format!("{}.{}", param(o.part), o.field);
            if o.wrapped {
                format!("{}: Some({value})", f.name)
            } else {
                format!("{}: {value}", f.name)
            }
        })
        .collect();
    let taken: Vec<String> = (0..sources.len())
        .map(|i| format!("{}: Self", param(i)))
        .collect();
    let src = format!(
        "impl{params} {ty} {{\n  pub fn from({}) -> Self = {} {{ {} }}\n}}\n",
        taken.join(", "),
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
            for (p, source) in f.params.iter_mut().zip(sources) {
                p.ty = source.clone();
            }
        }
    }
    Ok(items)
}
