//! `ayu compat`: whether a new version of a package's public API still
//! serves the callers written against an old one (SPEC §7.1).
//!
//! The public items (`pub`) of the main package are matched by name, and
//! each change is compatible, breaking, or unknown, with a reason:
//!
//! - **Functions.** A removed one, or one whose parameter or result types
//!   (or type parameters and their bounds) changed, is breaking. A new
//!   capability after `with` is breaking: every caller would have to
//!   declare it, and its capability budget allow it. So is a change to its
//!   labelled parameters (one added, removed or renamed, or a parameter
//!   becoming labelled or positional): calls write the labels. Renaming a
//!   positional parameter is not, as no call writes its name. When the contract's
//!   text changed, the solver checks that the new version asks no more
//!   (`old.requires ⇒ new.requires`) and promises no less (under both
//!   `requires`, `new.ensures ⇒ old.ensures`); a refutation is breaking,
//!   with the arguments where it fails ([`verify::contracts`]).
//! - **Structs.** Unless the struct is `opaque`, a removed, renamed,
//!   retyped or newly `private` field is breaking (callers read it), and so
//!   is an added field when other packages could build the struct (no field
//!   was `private`): their literals lack it.
//! - **Enums.** Unless the enum is `opaque`, an added variant is breaking
//!   (a `match` written against the old version is no longer exhaustive),
//!   and so is a removed one or one whose payload changed.
//! - **Both.** Becoming `opaque`, other type parameters, and a dropped
//!   `derives` trait are breaking.
//!
//! An addition is compatible. What is not checked, and said so: behavior
//! the contracts do not state (`ayu diff` compares that), termination,
//! resource use, traits and their impls, and the package's own
//! capabilities.

use std::collections::BTreeSet;
use std::path::{Path, PathBuf};

use crate::ast::{ContractKind, EnumDecl, FnDecl, Item, Program, StructDecl, TypeExpr};
use crate::error::CompileError;
use crate::module::Version as Semver;
use crate::parser::{OPAQUE_ATTR, PRIVATE_ATTR};
use crate::typeck::TProgram;
use crate::verify::{self, Implied};

/// What `ayu compat` says it does not check.
pub const NOT_CHECKED: &str = "behavior the contracts do not state (`ayu diff` compares it), termination, resource use, traits and their impls";

/// One version of a program: its syntax, for the declarations as written,
/// and its typed form, for the solver.
pub struct Version {
    ast: Program,
    typed: TProgram,
    /// The import path of the package whose API is compared: empty for the
    /// main package, `std/json` for a standard package.
    package: String,
}

impl Version {
    /// The program at `path` (a file, or a directory: the main package).
    pub fn load(path: &Path, files: &mut Vec<PathBuf>) -> Result<Version, CompileError> {
        let (ast, versions) = crate::package::load_versioned(path, files)?;
        let typed = crate::check_program(ast.clone(), crate::Mode::Build, files, versions)?;
        Ok(Version {
            ast,
            typed,
            package: String::new(),
        })
    }

    /// The standard package `std/<name>`, with the standard packages read
    /// from `std_root` (a version's `src/std`) instead of the compiler's own.
    pub fn load_std(
        name: &str,
        std_root: &Path,
        files: &mut Vec<PathBuf>,
    ) -> Result<Version, CompileError> {
        let package = format!("std/{name}");
        crate::on_compiler_stack(|| {
            let src = format!("import {package:?}\n");
            let ast = crate::package::load_text_with(&src, files, Some(std_root))?;
            let typed =
                crate::check_program(ast.clone(), crate::Mode::Build, files, Default::default())?;
            Ok(Version {
                ast,
                typed,
                package: package.clone(),
            })
        })
    }

    /// A program given as text.
    pub fn of_text(src: &str) -> Result<Version, CompileError> {
        let mut files = Vec::new();
        let ast = crate::package::load_text_into(src, &mut files)?;
        let typed =
            crate::check_program(ast.clone(), crate::Mode::Build, &files, Default::default())?;
        Ok(Version {
            ast,
            typed,
            package: String::new(),
        })
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Verdict {
    Compatible,
    Unknown,
    Breaking,
}

impl Verdict {
    pub fn name(self) -> &'static str {
        match self {
            Verdict::Compatible => "compatible",
            Verdict::Unknown => "unknown",
            Verdict::Breaking => "breaking",
        }
    }
}

/// One change to the public API.
#[derive(Debug, Clone, PartialEq)]
pub struct Entry {
    /// `fn clamp`, `struct Point`, `enum Shape`.
    pub item: String,
    pub verdict: Verdict,
    pub reason: String,
    /// For a refuted contract: the arguments (and `result`) where it fails.
    pub example: Vec<(String, String)>,
}

impl Entry {
    fn new(item: &str, verdict: Verdict, reason: impl Into<String>) -> Entry {
        Entry {
            item: item.to_string(),
            verdict,
            reason: reason.into(),
            example: Vec::new(),
        }
    }

    /// One line, as `ayu compat` prints it.
    pub fn describe(&self) -> String {
        let mut s = format!("{}: {}: {}", self.verdict.name(), self.item, self.reason);
        if !self.example.is_empty() {
            let xs: Vec<String> = self
                .example
                .iter()
                .map(|(n, v)| format!("{n} = {v}"))
                .collect();
            s += &format!("; e.g. when {}", xs.join(", "));
        }
        s
    }

    pub fn json(&self) -> String {
        use crate::json::quote;
        let xs: Vec<String> = self
            .example
            .iter()
            .map(|(n, v)| format!(r#"{{"name":{},"value":{}}}"#, quote(n), quote(v)))
            .collect();
        format!(
            r#"{{"item":{},"verdict":{},"reason":{},"example":[{}]}}"#,
            quote(&self.item),
            quote(self.verdict.name()),
            quote(&self.reason),
            xs.join(",")
        )
    }
}

/// The report: the changes, and how many public items did not change.
#[derive(Debug, Clone)]
pub struct Report {
    pub entries: Vec<Entry>,
    pub unchanged: usize,
}

impl Report {
    pub fn count(&self, v: Verdict) -> usize {
        self.entries.iter().filter(|e| e.verdict == v).count()
    }
}

/// The public items of the main package.
struct Api<'a> {
    fns: Vec<&'a FnDecl>,
    structs: Vec<&'a StructDecl>,
    enums: Vec<&'a EnumDecl>,
    /// The names of every item, public or not, of the main package.
    all: BTreeSet<String>,
}

fn api<'a>(p: &'a Program, package: &str) -> Api<'a> {
    let mut api = Api {
        fns: Vec::new(),
        structs: Vec::new(),
        enums: Vec::new(),
        all: BTreeSet::new(),
    };
    for item in &p.items {
        match item {
            Item::Fn(f) if f.package == package && !f.prelude && f.test.is_none() => {
                api.all.insert(short(package, &f.name).to_string());
                if f.public {
                    api.fns.push(f);
                }
            }
            Item::Struct(s) if s.package == package => {
                api.all.insert(short(package, &s.name).to_string());
                if s.public {
                    api.structs.push(s);
                }
            }
            Item::Enum(e) if e.package == package => {
                api.all.insert(short(package, &e.name).to_string());
                if e.public {
                    api.enums.push(e);
                }
            }
            _ => {}
        }
    }
    api
}

/// An item's name as its own package writes it: an imported package's
/// items are named `std/json.text` (public) or `std/json:digits` (private).
fn short<'a>(package: &str, name: &'a str) -> &'a str {
    if package.is_empty() {
        return name;
    }
    name.strip_prefix(package)
        .and_then(|n| n.strip_prefix(['.', ':']))
        .unwrap_or(name)
}

/// Compares the public API of `old` with `new`: the changes, breaking
/// first, then unknown, then compatible (each in the new version's order,
/// removed items last), and the count of those unchanged.
pub fn compare(old: &Version, new: &Version) -> Result<Report, String> {
    let (oa, na) = (api(&old.ast, &old.package), api(&new.ast, &new.package));
    // The names as the package writes them, so the two versions match.
    let os = |n: &str| short(&old.package, n).to_string();
    let ns = |n: &str| short(&new.package, n).to_string();
    let mut entries = Vec::new();
    let mut unchanged = 0;
    let mut removed = Vec::new();
    let gone = |kind: &str, name: &str, out: &mut Vec<Entry>| {
        let why = if na.all.contains(name) {
            "no longer public"
        } else {
            "removed (or renamed)"
        };
        out.push(Entry::new(
            &format!("{kind} {name}"),
            Verdict::Breaking,
            why,
        ));
    };
    let mut tally = |found: Vec<Entry>, out: &mut Vec<Entry>| {
        if found.is_empty() {
            unchanged += 1;
        }
        out.extend(found);
    };
    for f in &na.fns {
        let item = format!("fn {}", ns(&f.name));
        match oa.fns.iter().find(|o| os(&o.name) == ns(&f.name)) {
            None => entries.push(Entry::new(&item, Verdict::Compatible, "added")),
            Some(o) => tally(compare_fn(&item, old, o, new, f)?, &mut entries),
        }
    }
    for s in &na.structs {
        let item = format!("struct {}", ns(&s.name));
        match oa.structs.iter().find(|o| os(&o.name) == ns(&s.name)) {
            None => entries.push(Entry::new(&item, Verdict::Compatible, "added")),
            Some(o) => tally(compare_struct(&item, o, s), &mut entries),
        }
    }
    for e in &na.enums {
        let item = format!("enum {}", ns(&e.name));
        match oa.enums.iter().find(|o| os(&o.name) == ns(&e.name)) {
            None => entries.push(Entry::new(&item, Verdict::Compatible, "added")),
            Some(o) => tally(compare_enum(&item, o, e), &mut entries),
        }
    }
    for f in &oa.fns {
        if !na.fns.iter().any(|n| ns(&n.name) == os(&f.name)) {
            gone("fn", &os(&f.name), &mut removed);
        }
    }
    for s in &oa.structs {
        if !na.structs.iter().any(|n| ns(&n.name) == os(&s.name)) {
            gone("struct", &os(&s.name), &mut removed);
        }
    }
    for e in &oa.enums {
        if !na.enums.iter().any(|n| ns(&n.name) == os(&e.name)) {
            gone("enum", &os(&e.name), &mut removed);
        }
    }
    entries.extend(removed);
    // Breaking first, then unknown, then compatible; stable within each.
    entries.sort_by_key(|e| std::cmp::Reverse(e.verdict));
    Ok(Report { entries, unchanged })
}

/// A type as written, with the type parameters (and capability variables)
/// of `generics` numbered, so that renaming one changes nothing.
fn type_key(t: &TypeExpr, generics: &[String]) -> String {
    let name = |n: &str| match generics.iter().position(|g| g == n) {
        Some(i) => format!("#{i}"),
        None => n.to_string(),
    };
    match t {
        TypeExpr::Named(n, args, _) if args.is_empty() => name(n),
        TypeExpr::Named(n, args, _) => {
            let args: Vec<String> = args.iter().map(|a| type_key(a, generics)).collect();
            format!("{}[{}]", name(n), args.join(", "))
        }
        TypeExpr::Unit(_) => "()".into(),
        TypeExpr::Fn {
            params,
            ret,
            effects,
            ..
        } => {
            let ps: Vec<String> = params.iter().map(|a| type_key(a, generics)).collect();
            let mut s = format!("fn({})", ps.join(", "));
            if let Some(r) = ret {
                s += &format!(" -> {}", type_key(r, generics));
            }
            if !effects.is_empty() {
                let es: Vec<String> = effects.iter().map(|(e, _)| name(e)).collect();
                s += &format!(" with {}", es.join(", "));
            }
            s
        }
    }
}

/// A type as written.
fn show_type(t: &TypeExpr) -> String {
    type_key(t, &[])
}

/// What callers depend on in a function's signature, but its capabilities
/// and contract: the type parameters and their bounds, the parameter types,
/// the result, and the capability variables it is called with.
fn fn_key(f: &FnDecl) -> String {
    let generics: Vec<String> = f.generics.iter().chain(&f.effect_params).cloned().collect();
    let bounds: Vec<String> = f
        .bounds
        .iter()
        .map(|b| {
            let mut ts: Vec<String> = b
                .iter()
                .map(|t| {
                    let args: Vec<String> = t.args.iter().map(|a| type_key(a, &generics)).collect();
                    format!("{}[{}]", t.name, args.join(","))
                })
                .collect();
            ts.sort();
            ts.join("+")
        })
        .collect();
    let params: Vec<String> = f
        .params
        .iter()
        .map(|p| type_key(&p.ty, &generics))
        .collect();
    let ret = f
        .ret
        .as_ref()
        .map_or("()".to_string(), |t| type_key(t, &generics));
    let vars: Vec<String> = f
        .effects
        .iter()
        .filter(|(e, _)| f.effect_params.contains(e))
        .map(|(e, _)| type_key(&TypeExpr::Named(e.clone(), Vec::new(), f.span), &generics))
        .collect();
    format!(
        "[{}; {}]({}) -> {ret} with {}",
        bounds.join(", "),
        f.effect_params.len(),
        params.join(", "),
        vars.join(", ")
    )
}

/// A signature as written, without capabilities and contract.
fn show_fn(f: &FnDecl) -> String {
    let mut gens: Vec<String> = f
        .generics
        .iter()
        .zip(f.bounds.iter().chain(std::iter::repeat(&Vec::new())))
        .map(|(g, b)| {
            if b.is_empty() {
                g.clone()
            } else {
                let bs: Vec<&str> = b.iter().map(|t| t.name.as_str()).collect();
                format!("{g}: {}", bs.join(" + "))
            }
        })
        .collect();
    gens.extend(f.effect_params.iter().cloned());
    let gens = if gens.is_empty() {
        String::new()
    } else {
        format!("[{}]", gens.join(", "))
    };
    let ps: Vec<String> = f
        .params
        .iter()
        .map(|p| format!("{}: {}", p.name, show_type(&p.ty)))
        .collect();
    let ps = crate::typeck::with_star(&f.params, ps);
    let ret = f
        .ret
        .as_ref()
        .map_or(String::new(), |t| format!(" -> {}", show_type(t)));
    format!("fn {}{gens}({}){ret}", f.name, ps.join(", "))
}

/// The labelled parameters, in order, as calls write them: `scale: round:`,
/// or `(none)`.
fn labels(f: &FnDecl) -> String {
    let ls: Vec<String> = f
        .params
        .iter()
        .filter(|p| p.labelled)
        .map(|p| format!("{}:", p.name))
        .collect();
    if ls.is_empty() {
        "(none)".into()
    } else {
        ls.join(" ")
    }
}

/// The capabilities after `with`, without capability variables.
fn caps(f: &FnDecl) -> Vec<&str> {
    f.effects
        .iter()
        .map(|(e, _)| e.as_str())
        .filter(|e| !f.effect_params.iter().any(|v| v == e))
        .collect()
}

/// A function's clauses of one kind, as written: `requires x > 0, requires y > 0`.
fn clauses(f: &FnDecl, kind: ContractKind) -> String {
    let word = if kind == ContractKind::Requires {
        "requires"
    } else {
        "ensures"
    };
    let cs: Vec<String> = f
        .contracts
        .iter()
        .filter(|c| c.kind == kind)
        .map(|c| format!("{word} {}", c.text))
        .collect();
    if cs.is_empty() {
        "(none)".into()
    } else {
        cs.join(", ")
    }
}

fn compare_fn(
    item: &str,
    old: &Version,
    o: &FnDecl,
    new: &Version,
    n: &FnDecl,
) -> Result<Vec<Entry>, String> {
    let mut out = Vec::new();
    // Calls write the labels, so they are part of the signature (SPEC §6).
    let (ol, nl) = (labels(o), labels(n));
    if ol != nl {
        out.push(Entry::new(
            item,
            Verdict::Breaking,
            format!("labels changed: {ol} -> {nl}; every call that writes them must change"),
        ));
        return Ok(out);
    }
    if fn_key(o) != fn_key(n) {
        out.push(Entry::new(
            item,
            Verdict::Breaking,
            format!("signature changed: {} -> {}", show_fn(o), show_fn(n)),
        ));
        return Ok(out);
    }
    let (oc, nc) = (caps(o), caps(n));
    for c in nc.iter().filter(|c| !oc.contains(c)) {
        out.push(Entry::new(
            item,
            Verdict::Breaking,
            format!("needs capability {c}: every caller must declare it, and its capability budget allow it"),
        ));
    }
    for c in oc.iter().filter(|c| !nc.contains(c)) {
        out.push(Entry::new(
            item,
            Verdict::Compatible,
            format!("no longer needs capability {c}"),
        ));
    }
    let (oreq, nreq) = (
        clauses(o, ContractKind::Requires),
        clauses(n, ContractKind::Requires),
    );
    let (oens, nens) = (
        clauses(o, ContractKind::Ensures),
        clauses(n, ContractKind::Ensures),
    );
    if oreq == nreq && oens == nens {
        return Ok(out);
    }
    let (Some(fo), Some(fnew)) = (
        crate::diff::instance(&old.typed, &o.name),
        crate::diff::instance(&new.typed, &n.name),
    ) else {
        out.push(Entry::new(
            item,
            Verdict::Unknown,
            "its contract changed, and it is generic (or not compiled), so there is no instance for the solver",
        ));
        return Ok(out);
    };
    let (pre, post) = verify::contracts(&old.typed, fo, &new.typed, fnew)?;
    if oreq != nreq {
        out.push(match pre {
            Implied::Holds => Entry::new(
                item,
                Verdict::Compatible,
                format!("requires no more ({oreq} -> {nreq})"),
            ),
            Implied::Fails(example) => Entry {
                example,
                ..Entry::new(
                    item,
                    Verdict::Breaking,
                    format!(
                        "requires more: a call the old version accepted is refused ({oreq} -> {nreq})"
                    ),
                )
            },
            Implied::Unknown(why) => Entry::new(
                item,
                Verdict::Unknown,
                format!("whether it requires more ({oreq} -> {nreq}): {why}"),
            ),
        });
    }
    if oens != nens {
        out.push(match post {
            Implied::Holds => Entry::new(
                item,
                Verdict::Compatible,
                format!("promises no less ({oens} -> {nens})"),
            ),
            Implied::Fails(example) => Entry {
                example,
                ..Entry::new(
                    item,
                    Verdict::Breaking,
                    format!(
                        "promises less: a result the new version allows breaks the old guarantee ({oens} -> {nens})"
                    ),
                )
            },
            Implied::Unknown(why) => Entry::new(
                item,
                Verdict::Unknown,
                format!("whether it promises less ({oens} -> {nens}): {why}"),
            ),
        });
    }
    Ok(out)
}

/// A trait after `derives`, and where.
type Derive = (String, crate::error::Span);

fn is_opaque(attrs: &[crate::ast::Attribute]) -> bool {
    attrs.iter().any(|a| a.name == OPAQUE_ATTR)
}

/// What both structs and enums share: becoming opaque, type parameters,
/// `derives`.
fn compare_type(
    item: &str,
    (oo, no): (bool, bool),
    (og, ng): (usize, usize),
    (od, nd): (&[Derive], &[Derive]),
    out: &mut Vec<Entry>,
) {
    if no && !oo {
        out.push(Entry::new(
            item,
            Verdict::Breaking,
            "became opaque: other packages can no longer build it, read its insides or match on them",
        ));
    } else if oo && !no {
        out.push(Entry::new(item, Verdict::Compatible, "is no longer opaque"));
    }
    if og != ng {
        out.push(Entry::new(
            item,
            Verdict::Breaking,
            format!("takes {ng} type parameter(s) instead of {og}"),
        ));
    }
    for (d, _) in od {
        if !nd.iter().any(|(x, _)| x == d) {
            out.push(Entry::new(
                item,
                Verdict::Breaking,
                format!("no longer derives {d}"),
            ));
        }
    }
    for (d, _) in nd {
        if !od.iter().any(|(x, _)| x == d) {
            out.push(Entry::new(
                item,
                Verdict::Compatible,
                format!("now derives {d}"),
            ));
        }
    }
}

fn compare_struct(item: &str, o: &StructDecl, n: &StructDecl) -> Vec<Entry> {
    let mut out = Vec::new();
    let (oo, no) = (is_opaque(&o.attrs), is_opaque(&n.attrs));
    compare_type(
        item,
        (oo, no),
        (o.generics.len(), n.generics.len()),
        (&o.derives, &n.derives),
        &mut out,
    );
    let private = |f: &crate::ast::Field| f.attrs.iter().any(|a| a.name == PRIVATE_ATTR);
    let differ = o.fields.len() != n.fields.len()
        || o.fields.iter().zip(&n.fields).any(|(a, b)| {
            a.name != b.name
                || private(a) != private(b)
                || type_key(&a.ty, &o.generics) != type_key(&b.ty, &n.generics)
        });
    if !differ {
        return out;
    }
    if oo {
        out.push(Entry::new(
            item,
            Verdict::Compatible,
            "its fields changed, but it is opaque: other packages never saw them",
        ));
        return out;
    }
    if no {
        // Becoming opaque is reported; the fields no longer matter.
        return out;
    }
    // Other packages could build one if no field was hidden from them.
    let buildable = !o.fields.iter().any(private);
    for f in o.fields.iter().filter(|f| !private(f)) {
        match n.fields.iter().find(|x| x.name == f.name) {
            None => out.push(Entry::new(
                item,
                Verdict::Breaking,
                format!("field '{}' removed (or renamed)", f.name),
            )),
            Some(x) if private(x) => out.push(Entry::new(
                item,
                Verdict::Breaking,
                format!("field '{}' became private", f.name),
            )),
            Some(x) if type_key(&f.ty, &o.generics) != type_key(&x.ty, &n.generics) => {
                out.push(Entry::new(
                    item,
                    Verdict::Breaking,
                    format!(
                        "field '{}' changed type: {} -> {}",
                        f.name,
                        show_type(&f.ty),
                        show_type(&x.ty)
                    ),
                ))
            }
            Some(_) => {}
        }
    }
    for f in &n.fields {
        let before = o.fields.iter().find(|x| x.name == f.name);
        match before {
            None if buildable => out.push(Entry::new(
                item,
                Verdict::Breaking,
                format!(
                    "field '{}' added: a struct literal written against the old version lacks it",
                    f.name
                ),
            )),
            None => out.push(Entry::new(
                item,
                Verdict::Compatible,
                format!(
                    "field '{}' added; other packages could not build one (it has private fields)",
                    f.name
                ),
            )),
            Some(x) if private(x) && !private(f) => out.push(Entry::new(
                item,
                Verdict::Compatible,
                format!("field '{}' is no longer private", f.name),
            )),
            Some(_) => {}
        }
    }
    if out.is_empty() {
        out.push(Entry::new(
            item,
            Verdict::Compatible,
            "only its private fields changed",
        ));
    }
    out
}

fn compare_enum(item: &str, o: &EnumDecl, n: &EnumDecl) -> Vec<Entry> {
    let mut out = Vec::new();
    let (oo, no) = (is_opaque(&o.attrs), is_opaque(&n.attrs));
    compare_type(
        item,
        (oo, no),
        (o.generics.len(), n.generics.len()),
        (&o.derives, &n.derives),
        &mut out,
    );
    let payload = |v: &crate::ast::Variant, g: &[String]| -> Vec<String> {
        v.fields.iter().map(|(_, t)| type_key(t, g)).collect()
    };
    let differ = o.variants.len() != n.variants.len()
        || o.variants
            .iter()
            .zip(&n.variants)
            .any(|(a, b)| a.name != b.name || payload(a, &o.generics) != payload(b, &n.generics));
    if !differ || (no && !oo) {
        return out;
    }
    if oo {
        out.push(Entry::new(
            item,
            Verdict::Compatible,
            "its variants changed, but it is opaque: other packages never saw them",
        ));
        return out;
    }
    for v in &o.variants {
        match n.variants.iter().find(|x| x.name == v.name) {
            None => out.push(Entry::new(
                item,
                Verdict::Breaking,
                format!("variant '{}' removed (or renamed)", v.name),
            )),
            Some(x) if payload(v, &o.generics) != payload(x, &n.generics) => {
                let show = |v: &crate::ast::Variant| -> String {
                    let ts: Vec<String> = v.fields.iter().map(|(_, t)| show_type(t)).collect();
                    format!("{}({})", v.name, ts.join(", "))
                };
                out.push(Entry::new(
                    item,
                    Verdict::Breaking,
                    format!("variant changed: {} -> {}", show(v), show(x)),
                ))
            }
            Some(_) => {}
        }
    }
    for v in &n.variants {
        if !o.variants.iter().any(|x| x.name == v.name) {
            out.push(Entry::new(
                item,
                Verdict::Breaking,
                format!(
                    "variant '{}' added: a match written against the old version is no longer exhaustive",
                    v.name
                ),
            ));
        }
    }
    out
}

/// How far a version moves: what a release may change.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Bump {
    /// Fixes only: the API is the same.
    Patch,
    /// Additions, and compatible changes.
    Minor,
    /// Breaking changes.
    Major,
}

impl Bump {
    pub fn name(self) -> &'static str {
        match self {
            Bump::Patch => "patch",
            Bump::Minor => "minor",
            Bump::Major => "major",
        }
    }
}

/// The bump the report needs: major for a breaking change (and, with
/// `strict`, for an unknown one), minor for any other change, else patch.
pub fn needed(report: &Report, strict: bool) -> Bump {
    let worst = report.entries.iter().map(|e| e.verdict).max();
    match worst {
        Some(Verdict::Breaking) => Bump::Major,
        Some(Verdict::Unknown) if strict => Bump::Major,
        Some(_) => Bump::Minor,
        None => Bump::Patch,
    }
}

/// What going from `old` to `new` allows, or `None` if `new` is not later.
/// Before 1.0 everything moves down one place, as Cargo and Go read 0.x:
/// a minor bump may break, and a patch bump may add.
pub fn allows(old: Semver, new: Semver) -> Option<Bump> {
    if new <= old {
        return None;
    }
    Some(if new.0 > old.0 {
        Bump::Major
    } else if old.0 == 0 {
        if new.1 > old.1 {
            Bump::Major
        } else {
            Bump::Minor
        }
    } else if new.1 > old.1 {
        Bump::Minor
    } else {
        Bump::Patch
    })
}

/// The smallest version after `old` that allows `bump`.
pub fn next(old: Semver, bump: Bump) -> Semver {
    let Semver(ma, mi, pa) = old;
    match (bump, ma) {
        (Bump::Major, 0) => Semver(0, mi + 1, 0),
        (Bump::Major, _) => Semver(ma + 1, 0, 0),
        (Bump::Minor, 0) | (Bump::Patch, _) => Semver(ma, mi, pa + 1),
        (Bump::Minor, _) => Semver(ma, mi + 1, 0),
    }
}
