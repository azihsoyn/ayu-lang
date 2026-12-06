//! `ayu check --db`: the program's SQL, checked against a database without
//! running it (SPEC §13.6, `std/db`).
//!
//! A statement of `std/db` is a `t"..."` literal, so its text is in the
//! program. Each one given directly to `one`, `maybe`, `rows` or `run` is
//! prepared, which makes the database read it as it would when it runs, and
//! what the database says of it is compared with the program's types:
//!
//! - the statement itself: a table or a column that is not there, SQL that
//!   does not parse;
//! - each parameter with the type of its hole;
//! - the columns with what the rows are read as: a struct's fields by name,
//!   or one column for a type that is not a struct.
//!
//! A statement whose text is not all in one literal (SQL in a hole, a name
//! from `db.ident`, a `db.Sql` made elsewhere) is not checked, and is counted.

use std::collections::{HashMap, HashSet};

use crate::ast::{Item, Program, StructDecl};
use crate::db::{DbType, Describer, Shape};
use crate::derive;
use crate::error::Span;
use crate::typeck::{
    AdtKind, Callee, TExpr, TExprKind, TProgram, TemplateInfo, for_each_child_ref,
};
use crate::types::{Ty, TyKind};

/// What is wrong with a statement, at its literal.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Finding {
    pub span: Span,
    pub message: String,
}

#[derive(Debug, Default)]
pub struct Report {
    pub findings: Vec<Finding>,
    /// How many statements were prepared, and how many were not because
    /// their text is not all in one literal.
    pub checked: usize,
    pub skipped: usize,
}

/// Checks the statements of `prog` against the database at `url`. `ast` is
/// the same program as it was parsed, for the names its structs have in
/// rows. An `Err` is the database not being reached.
pub fn check(prog: &TProgram, ast: &Program, url: &str) -> Result<Report, String> {
    let mut db = Describer::connect(url)?;
    let cx = Cx::new(prog, ast);
    let mut report = Report::default();
    let mut seen = HashSet::new();
    for f in &prog.funcs {
        if f.prelude {
            continue;
        }
        // A literal given to a call is first kept in a local without a name:
        // which local holds which literal.
        let mut held: HashMap<u32, &TemplateInfo> = HashMap::new();
        each(&f.body, &mut |e| {
            if let TExprKind::SetLocal(local, value) = &e.kind {
                let unnamed = f
                    .local_names
                    .get(*local as usize)
                    .is_none_or(|(name, _, _)| name.is_none());
                if let (true, TExprKind::Call(..), Some(info)) =
                    (unnamed, &value.kind, cx.templates.get(&key(value.span)))
                {
                    held.insert(*local, info);
                }
            }
        });
        each(&f.body, &mut |e| {
            let TExprKind::Call(Callee::Func(j), args) = &e.kind else {
                return;
            };
            let callee = &prog.funcs[*j];
            let name = callee.name.split('[').next().unwrap_or(&callee.name);
            let Some(method) = name
                .strip_prefix("std/db:Pool.")
                .or_else(|| name.strip_prefix("std/db:Tx."))
            else {
                return;
            };
            if !matches!(method, "one" | "maybe" | "rows" | "run") {
                return;
            }
            let Some(q) = args.get(1) else { return };
            // A generic function is checked once for each of its instances.

            let info = match &q.kind {
                TExprKind::Call(..) => cx.templates.get(&key(q.span)).copied(),
                TExprKind::Move(local) | TExprKind::Local(local) => held.get(local).copied(),
                _ => None,
            };
            let Some(info) = info else {
                report.skipped += 1;
                return;
            };
            let Some(holes) = info
                .holes
                .iter()
                .map(|&t| cx.hole(t))
                .collect::<Option<Vec<Hole>>>()
            else {
                report.skipped += 1;
                return;
            };
            // A generic function is checked once for each of its instances.
            if !seen.insert((key(info.span), callee.ret)) {
                return;
            }
            report.checked += 1;
            let at = info.span;
            let mut say = |message: String| report.findings.push(Finding { span: at, message });
            let described = match db.describe(&statement(info)) {
                Ok(d) => d,
                Err(why) => return say(why),
            };
            for (i, (hole, param)) in holes.iter().zip(&described.params).enumerate() {
                if !hole.fits(param) {
                    say(format!(
                        "parameter ${} is {} in the database, and its hole gives {}",
                        i + 1,
                        shown(param),
                        hole.shown()
                    ));
                }
            }
            if method == "run" {
                return;
            }
            let mut names = HashSet::new();
            for c in &described.columns {
                if !names.insert(c.name.as_str()) {
                    say(format!(
                        "two columns are named `{}`: name one of them otherwise (`as`)",
                        c.name
                    ));
                }
            }
            // `Result[T, Error]`, `Result[Option[T], Error]` or `Result[List[T], Error]`.
            let Some(row) = cx.arg(callee.ret, 0).and_then(|t| match method {
                "one" => Some(t),
                _ => cx.arg(t, 0),
            }) else {
                return;
            };
            match cx.reads(row) {
                Reads::Struct(fields) => {
                    for field in fields {
                        let Some(c) = described.columns.iter().find(|c| c.name == field.key) else {
                            if !field.optional {
                                let have: Vec<&str> =
                                    described.columns.iter().map(|c| c.name.as_str()).collect();
                                say(format!(
                                    "no column is named `{}`, which the rows are read with: the statement gives {}",
                                    field.key,
                                    have.join(", ")
                                ));
                            }
                            continue;
                        };
                        column(&field.key, &field.reads, field.optional, c, &mut say);
                    }
                }
                Reads::Unknown => {}
                one => match described.columns.as_slice() {
                    [c] => column(&c.name, &one, cx.is_option(row), c, &mut say),
                    cs => say(format!(
                        "the statement gives {} columns, and the rows are read as one value: a type that is not a struct reads a row of one column",
                        cs.len()
                    )),
                },
            }
        });
    }
    report
        .findings
        .sort_by_key(|f| (f.span.file, f.span.line, f.span.col));
    report.findings.dedup();
    Ok(report)
}

fn each(e: &TExpr, f: &mut dyn FnMut(&TExpr)) {
    f(e);
    for_each_child_ref(e, &mut |c| each(c, f));
}

fn key(s: Span) -> (u32, usize, usize) {
    (s.file, s.line, s.col)
}

/// The statement as `std/db` sends it: `$1`, `$2` where its holes are.
fn statement(info: &TemplateInfo) -> String {
    let mut text = String::new();
    for (i, piece) in info.pieces.iter().enumerate() {
        if i > 0 {
            text.push_str(&format!("${i}"));
        }
        text.push_str(piece);
    }
    text
}

fn shown(ty: &DbType) -> String {
    match ty.name.strip_prefix('_') {
        Some(elem) if matches!(ty.shape, Shape::Array(_)) => format!("`{elem}[]`"),
        _ => format!("`{}`", ty.name),
    }
}

/// One column against what reads it.
fn column(
    key: &str,
    reads: &Reads,
    optional: bool,
    c: &crate::db::DbColumn,
    say: &mut impl FnMut(String),
) {
    if c.nullable == Some(true) && !optional {
        say(format!(
            "the column `{key}` may be null, and what reads it is not an `Option`: make it one, or give the statement a value for a null (`coalesce({key}, ...)`)"
        ));
    }
    if !reads.fits(&c.ty.shape) {
        say(format!(
            "the column `{key}` is {}, which a row gives as {}, and it is read as {}{}",
            shown(&c.ty),
            given(&c.ty.shape),
            reads.shown(),
            match (&c.ty.shape, reads) {
                (Shape::Text, Reads::Int | Reads::Float) if c.ty.name == "numeric" =>
                    ": read it as a `String`, or cast it in the statement (`::float8`, `::int8`)"
                        .to_string(),
                _ => String::new(),
            }
        ));
    }
}

fn given(shape: &Shape) -> String {
    match shape {
        Shape::Bool => "a Bool".into(),
        Shape::Int => "an Int".into(),
        Shape::Float => "a Float".into(),
        Shape::Text => "text".into(),
        Shape::Json => "JSON".into(),
        Shape::Array(of) => format!("a list of {}", given(of)),
    }
}

/// What a hole gives the statement.
#[derive(Debug, Clone)]
enum Hole {
    Int,
    Float,
    Bool,
    Text,
    Bytes,
    List(Box<Hole>),
}

impl Hole {
    /// Whether the database can take it for a parameter of type `param`.
    /// Every parameter is sent as text, for the database to read as the
    /// type it needs, so text fits any type and a number fits text.
    fn fits(&self, param: &DbType) -> bool {
        let texts = ["text", "varchar", "bpchar", "name", "unknown"];
        if texts.contains(&param.name.as_str()) {
            return !matches!(self, Hole::List(_));
        }
        match self {
            Hole::Text => !matches!(param.shape, Shape::Array(_)),
            Hole::Int => {
                matches!(param.shape, Shape::Int | Shape::Float) || param.name == "numeric"
            }
            Hole::Float => matches!(param.shape, Shape::Float) || param.name == "numeric",
            Hole::Bool => matches!(param.shape, Shape::Bool),
            Hole::Bytes => param.name == "bytea",
            Hole::List(of) => match (&param.shape, param.name.strip_prefix('_')) {
                (Shape::Array(elem), Some(name)) => of.fits(&DbType {
                    name: name.to_string(),
                    shape: (**elem).clone(),
                }),
                _ => false,
            },
        }
    }

    fn shown(&self) -> String {
        match self {
            Hole::Int => "an Int".into(),
            Hole::Float => "a Float".into(),
            Hole::Bool => "a Bool".into(),
            Hole::Text => "a String".into(),
            Hole::Bytes => "Bytes".into(),
            Hole::List(of) => format!("a list of {}", of.shown()),
        }
    }
}

/// What a row, or a column of one, is read as.
#[derive(Debug, Clone)]
enum Reads {
    Int,
    Float,
    Bool,
    Text,
    List(Box<Reads>),
    Struct(Vec<Field>),
    /// A type whose reading is its own (an enum, a `json.Value`, a
    /// `FromJson` written by hand): not checked.
    Unknown,
}

#[derive(Debug, Clone)]
struct Field {
    /// The column's name: the field's, as JSON names it.
    key: String,
    reads: Reads,
    optional: bool,
}

impl Reads {
    fn fits(&self, shape: &Shape) -> bool {
        match (self, shape) {
            // (What a `json` column holds is not known until it is read.)
            (Reads::Unknown | Reads::Struct(_), _) | (_, Shape::Json) => true,
            (Reads::Int, Shape::Int) => true,
            (Reads::Float, Shape::Float | Shape::Int) => true,
            (Reads::Bool, Shape::Bool) => true,
            (Reads::Text, Shape::Text) => true,
            (Reads::List(of), Shape::Array(elem)) => of.fits(elem),
            _ => false,
        }
    }

    fn shown(&self) -> String {
        match self {
            Reads::Int => "an Int".into(),
            Reads::Float => "a Float".into(),
            Reads::Bool => "a Bool".into(),
            Reads::Text => "a String".into(),
            Reads::List(of) => format!("a list of {}", of.shown()),
            Reads::Struct(_) => "a struct".into(),
            Reads::Unknown => "a value".into(),
        }
    }
}

struct Cx<'a> {
    prog: &'a TProgram,
    /// Every template literal, by where it is.
    templates: HashMap<(u32, usize, usize), &'a TemplateInfo>,
    /// The structs that derive their reading, by name.
    structs: HashMap<String, &'a StructDecl>,
}

impl<'a> Cx<'a> {
    fn new(prog: &'a TProgram, ast: &'a Program) -> Cx<'a> {
        let mut templates = HashMap::new();
        for f in &prog.funcs {
            for t in &f.templates {
                templates.insert(key(t.span), t);
            }
        }
        let mut structs = HashMap::new();
        for item in &ast.items {
            if let Item::Struct(s) = item
                && s.derives
                    .iter()
                    .any(|(d, _)| d == "Json" || d == "FromJson")
            {
                structs.insert(s.name.clone(), s);
            }
        }
        Cx {
            prog,
            templates,
            structs,
        }
    }

    /// The `i`-th type argument of an ADT's type.
    fn arg(&self, ty: Ty, i: usize) -> Option<Ty> {
        match self.prog.types.kind(ty) {
            TyKind::Adt(_, args) => args.get(i).copied(),
            _ => None,
        }
    }

    /// An ADT's name and type arguments.
    fn adt(&self, ty: Ty) -> Option<(&str, &[Ty])> {
        match self.prog.types.kind(ty) {
            TyKind::Adt(i, args) => Some((self.prog.adts[*i].name.as_str(), args.as_slice())),
            _ => None,
        }
    }

    fn is_option(&self, ty: Ty) -> bool {
        matches!(self.adt(ty), Some(("Option", _)))
    }

    /// What a hole of type `ty` gives; `None` for SQL and names, which
    /// are part of the statement's text.
    fn hole(&self, ty: Ty) -> Option<Hole> {
        match self.prog.types.kind(ty) {
            TyKind::Int => Some(Hole::Int),
            TyKind::Float => Some(Hole::Float),
            TyKind::Bool => Some(Hole::Bool),
            TyKind::Str => Some(Hole::Text),
            _ => match self.adt(ty)? {
                ("Bytes", _) => Some(Hole::Bytes),
                ("Option" | "PII", [of]) => self.hole(*of),
                ("List", [of]) => Some(Hole::List(Box::new(self.hole(*of)?))),
                _ => None,
            },
        }
    }

    fn reads(&self, ty: Ty) -> Reads {
        match self.prog.types.kind(ty) {
            TyKind::Int => Reads::Int,
            TyKind::Float => Reads::Float,
            TyKind::Bool => Reads::Bool,
            TyKind::Str => Reads::Text,
            TyKind::Adt(i, args) => {
                let adt = &self.prog.adts[*i];
                match (adt.name.as_str(), args.as_slice()) {
                    ("Option" | "PII" | "Secret", [of]) => self.reads(*of),
                    ("List", [of]) => Reads::List(Box::new(self.reads(*of))),
                    // (Bytes come as base64, which is text.)
                    ("Bytes", _) => Reads::Unknown,
                    _ => self.of_struct(adt, args).unwrap_or(Reads::Unknown),
                }
            }
            _ => Reads::Unknown,
        }
    }

    /// A struct that derives its reading: its fields by their names in JSON.
    fn of_struct(&self, adt: &crate::typeck::AdtDef, args: &[Ty]) -> Option<Reads> {
        let AdtKind::Struct { fields } = &adt.kind else {
            return None;
        };
        let decl = self.structs.get(&adt.name)?;
        let keys = derive::json_keys(decl).ok()?;
        if keys.len() != fields.len() {
            return None;
        }
        Some(Reads::Struct(
            fields
                .iter()
                .zip(keys)
                .map(|((_, ty), key)| {
                    // A field of the struct's own type parameter is the argument.
                    let ty = match self.prog.types.kind(*ty) {
                        TyKind::Param(n) => args.get(*n as usize).copied().unwrap_or(*ty),
                        _ => *ty,
                    };
                    Field {
                        key,
                        reads: match self.reads(ty) {
                            // (A struct in a column is JSON: not looked into.)
                            Reads::Struct(_) => Reads::Unknown,
                            other => other,
                        },
                        optional: self.is_option(ty),
                    }
                })
                .collect(),
        ))
    }
}
