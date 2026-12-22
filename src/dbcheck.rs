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
//! Each table of the program (`derives Table`) is compared with the database's
//! too. A program of several databases says which each statement and table is
//! of by a type (`derives Database`), and each is asked its own.
//!
//! A statement made of parts is checked where the program says every
//! statement it can be: SQL in a hole that is a literal, a variable set once,
//! either side of an `if`, an arm of a `match`, what a function of the
//! program returns. Each of them is prepared. One made in a loop, by
//! `db.join` or with a name from `db.ident` is not checked, and is counted.

use std::collections::{BTreeSet, HashMap, HashSet};

use crate::ast::{Item, Program, StructDecl, TypeExpr};
use crate::db::{DbType, Describer, Shape};
use crate::derive;
use crate::error::Span;
use crate::parser::NEWTYPE_ATTR;
use crate::typeck::{
    AdtKind, Callee, TExpr, TExprKind, TPat, TProgram, TemplateInfo, for_each_child_ref,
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
    /// How many calls had their statements prepared, and how many did not
    /// because the program does not say every statement they can be.
    pub checked: usize,
    pub skipped: usize,
    /// How many tables (`derives Table`) were compared with the database's.
    pub tables: usize,
    /// Where the calls that were not checked are.
    pub skipped_at: Vec<Span>,
}

/// Why a call is not checked.
pub const SKIPPED: &str =
    "what the statement is depends on the run: it is made in a loop, by db.join or with db.ident";

/// What `ayu check --db --json` adds to the report, with the comma before
/// it: `,"db":{"checked":2,"skipped":[...],"tables":1,"problems":[...]}`, or
/// `,"db_error":"..."` when the database was not reached. A place is a
/// file, a line and a column, as the report's other places are.
pub fn json(report: &Result<Report, String>, files: &[std::path::PathBuf]) -> String {
    use crate::json::quote;
    let report = match report {
        Ok(report) => report,
        Err(why) => return format!(",\"db_error\":{}", quote(why)),
    };
    let at = |span: Span| {
        let file = files
            .get(span.file as usize)
            .map(|f| f.display().to_string())
            .unwrap_or_default();
        format!(
            "\"file\":{},\"line\":{},\"col\":{}",
            quote(&file),
            span.line,
            span.col
        )
    };
    let problems: Vec<String> = report
        .findings
        .iter()
        .map(|f| format!("{{{},\"message\":{}}}", at(f.span), quote(&f.message)))
        .collect();
    let skipped: Vec<String> = report
        .skipped_at
        .iter()
        .map(|s| format!("{{{},\"why\":{}}}", at(*s), quote(SKIPPED)))
        .collect();
    format!(
        ",\"db\":{{\"checked\":{},\"skipped\":[{}],\"tables\":{},\"problems\":[{}]}}",
        report.checked,
        skipped.join(","),
        report.tables,
        problems.join(",")
    )
}

/// The databases `ayu check --db` is told of: each one's URL by its name, and
/// by `""` for the one that has none (`db.Main`).
pub type Urls = HashMap<String, String>;

/// The environment variable a database's URL is in, where `--db` does not
/// give it.
pub fn variable(name: &str) -> String {
    match name {
        "" => "DATABASE_URL".to_string(),
        _ => format!("{}_DATABASE_URL", name.to_uppercase()),
    }
}

/// A table of the program: the struct that derives `Table`, its name as
/// `@table` has it, where that is, and the name of its database.
struct TableOf<'a> {
    decl: &'a StructDecl,
    name: &'a str,
    at: Span,
    db: String,
}

/// A call that runs a statement: the function it is in, its statement, the
/// method, what it gives and the name of its database.
struct Run<'a> {
    inside: usize,
    q: &'a TExpr,
    method: &'a str,
    ret: Ty,
    /// The callee's name, with its type arguments: `...Pool.one[std/db.Main, Time]`.
    callee: &'a str,
    db: String,
}

/// The program's own databases: the type that marks each, and its name.
fn databases(ast: &Program) -> HashMap<&str, String> {
    ast.items
        .iter()
        .filter_map(|item| match item {
            Item::Struct(s) => {
                let name = derive::database_name(s).ok()??;
                Some((s.name.as_str(), name))
            }
            _ => None,
        })
        .collect()
}

/// The name of the database the type `marker` marks, as a struct of the
/// package `pkg` writes it.
fn marked(databases: &HashMap<&str, String>, pkg: &str, marker: &str) -> Option<String> {
    if marker.is_empty() || marker == "std/db.Main" {
        return Some(String::new());
    }
    [
        format!("{pkg}.{marker}"),
        format!("{pkg}:{marker}"),
        marker.to_string(),
    ]
    .iter()
    .find_map(|name| databases.get(name.as_str()).cloned())
}

/// Checks the statements of `prog` and its tables against their databases.
/// `ast` is the same program as it was parsed, for the names its structs have
/// in rows. `given` is the URLs `--db` gives; another is looked for with
/// `env`, by its variable. An `Err` is why a database was not asked; it does
/// not say a URL.
pub fn check(
    prog: &TProgram,
    ast: &Program,
    given: &Urls,
    env: &dyn Fn(&str) -> Option<String>,
) -> Result<Report, String> {
    let cx = Cx::new(prog, ast);
    let mut report = Report::default();
    let databases = databases(ast);
    let tables: Vec<TableOf> = ast
        .items
        .iter()
        .filter_map(|item| match item {
            Item::Struct(s) if s.derives.iter().any(|(n, _)| n == "Table") => {
                let (name, marker, at) = derive::table_name(s)?;
                Some(TableOf {
                    decl: s,
                    name,
                    at,
                    db: marked(&databases, &s.package, marker)?,
                })
            }
            _ => None,
        })
        .collect();
    let mut runs: Vec<Run> = Vec::new();
    for (fi, f) in prog.funcs.iter().enumerate() {
        // The program's statements, not the standard library's own (the
        // `select 1` of `db.ping`).
        if f.prelude || f.name.starts_with("std/") {
            continue;
        }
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
            let [on, q, ..] = args.as_slice() else { return };
            // `Pool[Billing]`: the database is in the type.
            let db = cx
                .arg(on.ty, 0)
                .and_then(|d| cx.adt(d))
                .and_then(|(marker, _)| marked(&databases, "", marker));
            let Some(db) = db else {
                report.skipped += 1;
                report.skipped_at.push(q.span);
                return;
            };
            runs.push(Run {
                inside: fi,
                q,
                method,
                ret: callee.ret,
                callee: &callee.name,
                db,
            });
        });
    }
    let mut connected = connect(
        databases.values(),
        tables
            .iter()
            .map(|t| &t.db)
            .chain(runs.iter().map(|r| &r.db)),
        given,
        env,
    )?;
    let mut seen = HashSet::new();
    // Each problem, and the statement it is in where the statement is made
    // of parts.
    let mut found: Vec<(Span, String, String)> = Vec::new();
    for t in &tables {
        let db = connected.get_mut(&t.db).expect("connected above");
        report.tables += 1;
        cx.table(t, db, &mut |at, message| {
            found.push((at, message, String::new()));
        });
    }
    for Run {
        inside: fi,
        q,
        method,
        ret,
        callee,
        db: name,
    } in runs
    {
        let db = connected.get_mut(&name).expect("connected above");
        // Every statement the argument can be: one for a literal, more
        // where its parts are chosen as the program runs.
        let Some(alts) = cx.sqls(fi, q, &HashMap::new(), 0) else {
            report.skipped += 1;
            report.skipped_at.push(q.span);
            continue;
        };
        // A generic function is checked once for each of its instances.
        if !seen.insert((key(q.span), callee, name.clone())) {
            continue;
        }
        report.checked += 1;
        for alt in &alts {
            let (text, holes) = alt.statement();
            let at = alt.span;
            let note = if alt.assembled {
                format!(", in `{}`", text.trim())
            } else {
                String::new()
            };
            let mut say =
                |message: String| found.push((at, of_database(&name, message), note.clone()));
            if let Some(kind) = alt.of_every_row() {
                say(format!(
                    "this `{kind}` is of every row when none of the conditions of `db.all_of` is there (it is `where true` then): give the `where` a condition that is always there"
                ));
            }
            let described = match db.describe(&text) {
                Ok(d) => d,
                Err(why) => {
                    say(why);
                    continue;
                }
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
                continue;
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
            let Some(row) = cx.arg(ret, 0).and_then(|t| match method {
                "one" => Some(t),
                _ => cx.arg(t, 0),
            }) else {
                continue;
            };
            if let Some(fields) = cx.columns(row) {
                for field in fields {
                    let Some(c) = described.columns.iter().find(|c| c.name == field.key) else {
                        let have: Vec<&str> =
                            described.columns.iter().map(|c| c.name.as_str()).collect();
                        say(format!(
                            "no column is named `{}`, which the rows are read with: the statement gives {}",
                            field.key,
                            have.join(", ")
                        ));
                        continue;
                    };
                    column(&field.key, &field.reads, field.optional, c, &mut say);
                }
                continue;
            }
            match cx.reads_as(&last_argument(callee), row) {
                Reads::Unknown => {}
                one => match described.columns.as_slice() {
                    [c] => column(&c.name, &one, cx.is_option(row), c, &mut say),
                    cs => say(format!(
                        "the statement gives {} columns, and the rows are read as one value: a type that is not a struct reads a row of one column",
                        cs.len()
                    )),
                },
            }
        }
    }
    // A problem that several of a call's statements have is said once, with
    // the first of them.
    found.sort_by(|a, b| (key(a.0), &a.1).cmp(&(key(b.0), &b.1)));
    found.dedup();
    let mut i = 0;
    while i < found.len() {
        let (span, message, note) = &found[i];
        let same = found[i..]
            .iter()
            .take_while(|(s, m, _)| s == span && m == message)
            .count();
        let more = match same - 1 {
            0 => String::new(),
            n => format!(", and in {n} more of the statements this can be"),
        };
        report.findings.push(Finding {
            span: *span,
            message: format!("{message}{note}{more}"),
        });
        i += same;
    }
    Ok(report)
}

/// The last type argument of a function's instance, as a type: `Array[Time]` of
/// `std/db:Pool.one[std/db.Main, Array[Time]]`. What is no name with arguments
/// (a tuple, a function) is a name no type has.
fn last_argument(callee: &str) -> TypeExpr {
    /// The parts of `list` between its commas, those in brackets aside.
    fn parts(list: &str) -> Vec<&str> {
        let (mut depth, mut from, mut out) = (0, 0, Vec::new());
        for (i, c) in list.char_indices() {
            match c {
                '[' | '(' => depth += 1,
                ']' | ')' => depth -= 1,
                ',' if depth == 0 => {
                    out.push(list[from..i].trim());
                    from = i + 1;
                }
                _ => {}
            }
        }
        out.push(list[from..].trim());
        out
    }
    fn named(text: &str) -> TypeExpr {
        match text.split_once('[') {
            Some((name, args)) if text.ends_with(']') => TypeExpr::Named(
                name.to_string(),
                parts(&args[..args.len() - 1])
                    .into_iter()
                    .map(named)
                    .collect(),
                Span::default(),
            ),
            _ => TypeExpr::Named(text.to_string(), Vec::new(), Span::default()),
        }
    }
    match named(callee) {
        TypeExpr::Named(_, mut args, _) if !args.is_empty() => args.remove(args.len() - 1),
        whole => whole,
    }
}

/// A problem, with the database it is of where that has a name.
fn of_database(name: &str, message: String) -> String {
    match name {
        "" => message,
        _ => format!("{name}: {message}"),
    }
}

/// Connects to each of the databases `used`, by its name. Every one that has
/// no URL is said at once.
fn connect<'a>(
    names: impl Iterator<Item = &'a String>,
    used: impl Iterator<Item = &'a String>,
    given: &Urls,
    env: &dyn Fn(&str) -> Option<String>,
) -> Result<HashMap<String, Describer>, String> {
    let used: BTreeSet<&String> = used.collect();
    let names: BTreeSet<&String> = names.collect();
    let known = || {
        let all: Vec<&str> = names.iter().map(|n| n.as_str()).collect();
        all.join(", ")
    };
    let mut unknown: Vec<&String> = given
        .keys()
        .filter(|n| !n.is_empty() && !names.contains(n))
        .collect();
    unknown.sort();
    if let Some(name) = unknown.first() {
        return Err(match names.is_empty() {
            true => format!(
                "`{name}` is not a database of the program, which names none (`@database(\"{name}\")`)"
            ),
            false => format!(
                "`{name}` is not a database of the program, whose databases are {}",
                known()
            ),
        });
    }
    if given.contains_key("") && !used.iter().any(|n| n.is_empty()) && !used.is_empty() {
        return Err(format!(
            "every statement and table of the program is of a database with a name ({0}), so say which the URL is of: `--db {1}=<url>`",
            known(),
            used.iter().next().expect("one is used")
        ));
    }
    let mut urls = Vec::new();
    let mut missing = Vec::new();
    for name in used {
        // (An empty variable is one that is not set.)
        match given
            .get(name)
            .cloned()
            .or_else(|| env(&variable(name)).filter(|url| !url.is_empty()))
        {
            Some(url) => urls.push((name, url)),
            None if name.is_empty() => missing.push(
                "it needs a database: give its URL after --db, or set DATABASE_URL".to_string(),
            ),
            None => missing.push(format!(
                "it needs the database `{name}`: give its URL as `--db {name}=<url>`, or set {}",
                variable(name)
            )),
        }
    }
    if !missing.is_empty() {
        return Err(missing.join("; "));
    }
    let mut connected = HashMap::new();
    for (name, url) in urls {
        let db = Describer::connect(&url).map_err(|why| match name.as_str() {
            "" => format!("the database was not reached: {why}"),
            _ => format!("the database `{name}` was not reached: {why}"),
        })?;
        connected.insert(name.clone(), db);
    }
    Ok(connected)
}

fn each<'a>(e: &'a TExpr, f: &mut dyn FnMut(&'a TExpr)) {
    f(e);
    for_each_child_ref(e, &mut |c| each(c, f));
}

fn key(s: Span) -> (u32, usize, usize) {
    (s.file, s.line, s.col)
}

/// One statement an expression can be.
#[derive(Debug, Clone)]
struct Alt {
    segs: Vec<Seg>,
    /// The literal the statement starts as.
    span: Span,
    /// Whether it is made of more than the literal where it is run.
    assembled: bool,
}

#[derive(Debug, Clone)]
enum Seg {
    Text(String),
    Param(Hole),
    /// Around the conditions of a `db.all_of` that may all be left out:
    /// it is `true` then.
    Open,
    Shut,
}

impl Alt {
    /// The statement as `std/db` sends it, `$1`, `$2` where its values
    /// are, and what gives each.
    fn statement(&self) -> (String, Vec<Hole>) {
        let mut text = String::new();
        let mut holes = Vec::new();
        for seg in &self.segs {
            match seg {
                Seg::Text(t) => text.push_str(t),
                Seg::Param(h) => {
                    holes.push(h.clone());
                    text.push_str(&format!("${}", holes.len()));
                }
                Seg::Open | Seg::Shut => {}
            }
        }
        (text, holes)
    }

    /// `update` or `delete`, where the statement is one whose `where` is
    /// only a `db.all_of` that may have no condition: it is then of
    /// every row.
    fn of_every_row(&self) -> Option<&'static str> {
        let open = self.segs.iter().position(|s| matches!(s, Seg::Open))?;
        let mut depth = 0;
        let mut shut = open;
        for (i, seg) in self.segs.iter().enumerate().skip(open) {
            match seg {
                Seg::Open => depth += 1,
                Seg::Shut => {
                    depth -= 1;
                    if depth == 0 {
                        shut = i;
                        break;
                    }
                }
                _ => {}
            }
        }
        let text = |segs: &[Seg]| -> String {
            segs.iter()
                .map(|s| match s {
                    Seg::Text(t) => t.to_lowercase(),
                    Seg::Param(_) => "$".to_string(),
                    Seg::Open | Seg::Shut => String::new(),
                })
                .collect()
        };
        let before = text(&self.segs[..open]);
        let after = text(&self.segs[shut + 1..]);
        let kind = match before.split_whitespace().next()? {
            "update" => "update",
            "delete" => "delete",
            _ => return None,
        };
        // Only parentheses between `where` and the conditions, and nothing
        // after them but what the statement gives back.
        let before = before.trim_end_matches(|c: char| c == '(' || c.is_whitespace());
        let after = after.trim_start_matches(|c: char| c == ')' || c.is_whitespace());
        let only = before.ends_with("where")
            && !before[..before.len() - 5].ends_with(|c: char| c.is_alphanumeric() || c == '_')
            && (after.is_empty() || after.starts_with("returning") || after == ";");
        only.then_some(kind)
    }
}

/// How many statements one call may be before it is not checked.
const MOST: usize = 64;

/// The elements of a list written out in the program.
fn list<'a>(prog: &TProgram, e: &'a TExpr) -> Option<Vec<&'a TExpr>> {
    // A literal is an array, one node: the capacity, then its elements in
    // order. The parts of a template literal are one too. `[a, b].to_list()`
    // is the list of them.
    match &e.kind {
        TExprKind::ArrayOp(crate::typeck::ArrayOp::New, args, _) if !args.is_empty() => {
            return Some(args[1..].iter().collect());
        }
        // `[a, b].to_list()`: the array is set to a local that the prelude's
        // `array_to_list` is called with.
        TExprKind::Block(set, Some(call)) if set.len() == 1 => {
            if let TExprKind::SetLocal(to, array) = &set[0].kind
                && let TExprKind::Call(Callee::Func(j), args) = &call.kind
                && let [arg] = args.as_slice()
                && matches!(&arg.kind, TExprKind::Local(l) | TExprKind::Move(l) if l == to)
                && prog.funcs[*j].prelude
                && crate::typeck::prelude_name(&prog.funcs[*j].name)
                    .split('[')
                    .next()
                    == Some("array_to_list")
            {
                return list(prog, array);
            }
            return None;
        }
        _ => {}
    }
    let mut items = Vec::new();
    let mut at = e;
    loop {
        match &at.kind {
            TExprKind::Alloc {
                tag: Some(1),
                fields,
                ..
            } if fields.len() == 2 => {
                items.push(&fields[0]);
                at = &fields[1];
            }
            TExprKind::Alloc {
                tag: Some(0),
                fields,
                ..
            } if fields.is_empty() => return Some(items),
            _ => return None,
        }
    }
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
    /// A `Time`, a `Date` or a `DateTime`.
    Moment(&'static str),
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
            // The text of a `Time` would lose its offset in a `timestamp`, and
            // that of the others would be read in the session's time zone in a
            // `timestamptz`, both without an error.
            Hole::Moment(of) => match *of {
                "Time" => param.name == "timestamptz",
                "DateTime" => param.name == "timestamp",
                _ => matches!(param.name.as_str(), "date" | "timestamp"),
            },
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
            Hole::Moment(of) => format!("a {of}"),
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
    /// `Time`, `Date` or `DateTime`, which are read from text.
    Moment(&'static str),
    List(Box<Reads>),
    /// A type whose reading is its own (a struct or an enum in a column of
    /// JSON, a `json.Value`, a `FromJson` written by hand): not checked.
    Unknown,
}

#[derive(Debug, Clone)]
struct Field {
    /// The column's name: the field's, or what its `@column` says.
    key: String,
    reads: Reads,
    optional: bool,
}

impl Reads {
    fn fits(&self, shape: &Shape) -> bool {
        match (self, shape) {
            // (What a `json` column holds is not known until it is read.)
            (Reads::Unknown, _) | (_, Shape::Json) => true,
            (Reads::Int, Shape::Int) => true,
            (Reads::Float, Shape::Float | Shape::Int) => true,
            (Reads::Bool, Shape::Bool) => true,
            (Reads::Text | Reads::Moment(_), Shape::Text) => true,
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
            Reads::Moment(name) => format!("a {name}"),
            Reads::List(of) => format!("a list of {}", of.shown()),
            Reads::Unknown => "a value".into(),
        }
    }
}

struct Cx<'a> {
    prog: &'a TProgram,
    /// Every template literal, by where it is.
    templates: HashMap<(u32, usize, usize), &'a TemplateInfo>,
    /// The structs that derive `Row`, by name.
    structs: HashMap<String, &'a StructDecl>,
    /// The newtypes, by name, and whether one is read as what it wraps (it
    /// derives `FromJson`). In `prog` each is the type it wraps.
    newtypes: HashMap<&'a str, bool>,
    /// The functions that leave early (`return`, `?`): what they give is
    /// not only their last expression.
    returns: Vec<bool>,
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
                && s.derives.iter().any(|(d, _)| d == "Row")
            {
                structs.insert(s.name.clone(), s);
            }
        }
        let mut newtypes = HashMap::new();
        for item in &ast.items {
            if let Item::Enum(e) = item
                && e.attrs.iter().any(|a| a.name == NEWTYPE_ATTR)
            {
                let read = e
                    .derives
                    .iter()
                    .any(|(d, _)| matches!(d.as_str(), "Json" | "FromJson"));
                newtypes.insert(e.name.as_str(), read);
            }
        }
        let mut returns = Vec::new();
        for f in &prog.funcs {
            let mut leaves = false;
            each(&f.body, &mut |e| {
                leaves |= matches!(e.kind, TExprKind::Return(_))
            });
            returns.push(leaves);
        }
        Cx {
            prog,
            templates,
            structs,
            newtypes,
            returns,
        }
    }

    /// Every statement the expression `e` of function `fi` can be, where
    /// that is known from the program: a literal; a literal with SQL in a
    /// hole, for each statement the hole can be; a variable set once; either
    /// side of an `if`, each arm of a `match`; a call of a function of the
    /// program, with `env` holding what its parameters are. `None` where
    /// it is not known (a loop, `db.join`, a name from `db.ident`), or
    /// there are more than [`MOST`].
    fn sqls(
        &self,
        fi: usize,
        e: &TExpr,
        env: &HashMap<u32, Vec<Alt>>,
        depth: usize,
    ) -> Option<Vec<Alt>> {
        if depth > 12 {
            return None;
        }
        let few = |alts: Vec<Alt>| (alts.len() <= MOST).then_some(alts);
        match &e.kind {
            TExprKind::Block(_, Some(last)) => self.sqls(fi, last, env, depth),
            TExprKind::If(_, a, Some(b)) => {
                let mut alts = self.sqls(fi, a, env, depth)?;
                alts.extend(self.sqls(fi, b, env, depth)?);
                few(alts)
            }
            TExprKind::Match { arms, .. } => {
                let mut alts = Vec::new();
                for arm in arms {
                    alts.extend(self.sqls(fi, &arm.body, env, depth)?);
                }
                few(alts)
            }
            TExprKind::Local(local) | TExprKind::Move(local) => {
                if let Some(alts) = env.get(local) {
                    return Some(alts.clone());
                }
                // A variable set once is what it is set to.
                let mut times = 0;
                let mut alts = None;
                each(&self.prog.funcs[fi].body, &mut |x| {
                    if let TExprKind::SetLocal(set, value) = &x.kind
                        && set == local
                    {
                        times += 1;
                        if times == 1 {
                            alts = self.sqls(fi, value, env, depth + 1);
                        }
                    }
                });
                match times {
                    1 => alts,
                    0 => self.bound(fi, *local, env, depth + 1),
                    _ => None,
                }
            }
            TExprKind::Call(Callee::Func(j), args) => {
                let callee = &self.prog.funcs[*j];
                let literal = self
                    .templates
                    .get(&key(e.span))
                    .filter(|_| callee.name.contains("from_template"));
                if let Some(info) = literal {
                    let parts = list(self.prog, self.value_of(fi, args.get(1)?, 0)?)?;
                    if parts.len() != info.holes.len() {
                        return None;
                    }
                    let mut alts = vec![Alt {
                        segs: vec![Seg::Text(info.pieces[0].clone())],
                        span: info.span,
                        assembled: false,
                    }];
                    for (i, (ty, part)) in info.holes.iter().zip(parts).enumerate() {
                        if let Some(hole) = self.hole(*ty).map(|h| self.timed(h, part)) {
                            for alt in &mut alts {
                                alt.segs.push(Seg::Param(hole.clone()));
                            }
                        } else if *ty == info.ty {
                            // SQL in the hole: `part` is `hole(sql)`.
                            let TExprKind::Call(_, of) = &part.kind else {
                                return None;
                            };
                            let inner = self.sqls(fi, of.first()?, env, depth + 1)?;
                            if alts.len() * inner.len() > MOST {
                                return None;
                            }
                            let mut both = Vec::new();
                            for alt in &alts {
                                for more in &inner {
                                    let mut alt = alt.clone();
                                    alt.segs.extend(more.segs.iter().cloned());
                                    alt.assembled = true;
                                    both.push(alt);
                                }
                            }
                            alts = both;
                        } else {
                            return None;
                        }
                        for alt in &mut alts {
                            alt.segs.push(Seg::Text(info.pieces[i + 1].clone()));
                        }
                    }
                    return Some(alts);
                }
                // `db.all_of`, `db.any_of` over a list written out: the
                // conditions that are there are some of these, and each is
                // an expression of its own, so the statement with all of
                // them is right exactly when each of the statements the
                // run can make is.
                let name = callee.name.split('[').next().unwrap_or(&callee.name);
                if let "std/db.all_of" | "std/db.any_of" = name {
                    let between = if name.ends_with("all_of") {
                        " and "
                    } else {
                        " or "
                    };
                    let mut segs = Vec::new();
                    // Whether a condition is there whatever the run.
                    let mut always = false;
                    let known = self.written(fi, args.first()?, depth, &mut |items| {
                        for item in items {
                            let mut left_out = false;
                            for alt in self.sqls(fi, item, env, depth + 1)? {
                                let blank = alt
                                    .segs
                                    .iter()
                                    .all(|s| matches!(s, Seg::Text(t) if t.is_empty()));
                                if blank {
                                    left_out = true;
                                    continue;
                                }
                                segs.push(Seg::Text(
                                    if segs.is_empty() { "((" } else { between }.to_string(),
                                ));
                                if !segs.is_empty() && segs.len() > 1 {
                                    segs.push(Seg::Text("(".to_string()));
                                }
                                segs.extend(alt.segs);
                                segs.push(Seg::Text(")".to_string()));
                            }
                            always |= !left_out;
                        }
                        Some(())
                    });
                    known?;
                    if segs.is_empty() {
                        let none = if between == " and " { "true" } else { "false" };
                        segs.push(Seg::Text(none.to_string()));
                    } else {
                        segs.push(Seg::Text(")".to_string()));
                    }
                    if between == " and " && !always {
                        segs.insert(0, Seg::Open);
                        segs.push(Seg::Shut);
                    }
                    return Some(vec![Alt {
                        segs,
                        span: e.span,
                        assembled: true,
                    }]);
                }
                if callee.prelude
                    || callee.closure
                    || callee.name.starts_with("std/")
                    || self.returns[*j]
                    || callee.ret != e.ty
                {
                    return None;
                }
                // A function of the program: its body, with the SQL it is given.
                let mut given = HashMap::new();
                for (i, arg) in args.iter().enumerate() {
                    if arg.ty == e.ty
                        && let Some(alts) = self.sqls(fi, arg, env, depth + 1)
                    {
                        given.insert(i as u32, alts);
                    }
                }
                let mut alts = self.sqls(*j, &callee.body, &given, depth + 1)?;
                for alt in &mut alts {
                    alt.assembled = true;
                }
                Some(alts)
            }
            _ => None,
        }
    }

    /// What the variable `local` is where a `match` binds it: the SQL in
    /// `Some(sql)` of what `db.values` or `db.set` made.
    fn bound(
        &self,
        fi: usize,
        local: u32,
        env: &HashMap<u32, Vec<Alt>>,
        depth: usize,
    ) -> Option<Vec<Alt>> {
        let mut alts = None;
        let mut times = 0;
        each(&self.prog.funcs[fi].body, &mut |x| {
            let TExprKind::Match { scrut, arms, .. } = &x.kind else {
                return;
            };
            let binds = arms.iter().any(|arm| match &arm.pat {
                TPat::Ctor { fields, .. } => {
                    matches!(fields.as_slice(), [(TPat::Bind(b), _)] if *b == local)
                }
                _ => false,
            });
            if binds {
                times += 1;
                alts = self.made(fi, scrut, env, depth + 1);
            }
        });
        if times == 1 { alts } else { None }
    }

    /// The SQL in the `Some` that `db.values(rows, row)` or
    /// `db.set(assignments)` gives, which `e` is a call of.
    fn made(
        &self,
        fi: usize,
        e: &TExpr,
        env: &HashMap<u32, Vec<Alt>>,
        depth: usize,
    ) -> Option<Vec<Alt>> {
        if depth > 12 {
            return None;
        }
        let (j, args) = match &e.kind {
            TExprKind::Call(Callee::Func(j), args) => (*j, args),
            // A call with an array written out as its argument: the array
            // is set to a local first, which `written` finds.
            TExprKind::Block(_, Some(call)) => return self.made(fi, call, env, depth + 1),
            TExprKind::Local(local) | TExprKind::Move(local) => {
                let mut times = 0;
                let mut alts = None;
                each(&self.prog.funcs[fi].body, &mut |x| {
                    if let TExprKind::SetLocal(set, value) = &x.kind
                        && set == local
                    {
                        times += 1;
                        alts = self.made(fi, value, env, depth + 1);
                    }
                });
                return if times == 1 { alts } else { None };
            }
            _ => return None,
        };
        let callee = &self.prog.funcs[j];
        match callee.name.split('[').next().unwrap_or(&callee.name) {
            // Every row is what the one function makes, so the statement
            // with one row is right exactly when the one with more is.
            "std/db.values" => {
                let mut row = None;
                self.closure(fi, args.get(1)?, depth, &mut |func| {
                    row = self.sqls(
                        func,
                        &self.prog.funcs[func].body,
                        &HashMap::new(),
                        depth + 1,
                    );
                });
                match row?.as_slice() {
                    [one] => Some(vec![Alt {
                        segs: one.segs.clone(),
                        span: e.span,
                        assembled: true,
                    }]),
                    _ => None,
                }
            }
            // Each assignment is of its own column, so the statement with
            // all of them is right exactly when one with some of them is.
            // (An assignment that is one of several has each in a
            // statement, the others with it.)
            "std/db.set" => {
                let mut each_of: Vec<Vec<Alt>> = Vec::new();
                self.written(fi, args.first()?, depth, &mut |items| {
                    for item in items {
                        let mut there = self.sqls(fi, item, env, depth + 1)?;
                        there.retain(|alt| {
                            !alt.segs
                                .iter()
                                .all(|s| matches!(s, Seg::Text(t) if t.is_empty()))
                        });
                        if !there.is_empty() {
                            each_of.push(there);
                        }
                    }
                    Some(())
                })?;
                let most = each_of.iter().map(Vec::len).max().unwrap_or(0);
                Some(
                    (0..most)
                        .map(|k| {
                            let mut segs = Vec::new();
                            for of in &each_of {
                                if !segs.is_empty() {
                                    segs.push(Seg::Text(", ".to_string()));
                                }
                                segs.extend(of[k.min(of.len() - 1)].segs.iter().cloned());
                            }
                            Alt {
                                segs,
                                span: e.span,
                                assembled: true,
                            }
                        })
                        .collect(),
                )
            }
            _ => None,
        }
    }

    /// Gives `then` the function of the closure `e` is, where it is
    /// written in the program: there, or in a variable set once.
    fn closure(&self, fi: usize, e: &TExpr, depth: usize, then: &mut dyn FnMut(usize)) {
        if depth > 12 {
            return;
        }
        match &e.kind {
            TExprKind::MakeClosure { func, .. } => then(*func),
            TExprKind::Local(local) | TExprKind::Move(local) => {
                let mut values = 0;
                each(&self.prog.funcs[fi].body, &mut |x| {
                    if let TExprKind::SetLocal(set, _) = &x.kind
                        && set == local
                    {
                        values += 1;
                    }
                });
                if values != 1 {
                    return;
                }
                each(&self.prog.funcs[fi].body, &mut |x| {
                    if let TExprKind::SetLocal(set, value) = &x.kind
                        && set == local
                    {
                        self.closure(fi, value, depth + 1, then);
                    }
                });
            }
            _ => {}
        }
    }

    /// Gives `then` the elements of the list `e` is, where it is written
    /// out in the program: there, or in a variable set once.
    /// What `e` is, through the compiler's own temporaries: a call's
    /// arguments may be bound to unnamed locals first (a template literal's
    /// pieces, parts and names are).
    fn value_of<'p>(&'p self, fi: usize, e: &'p TExpr, depth: usize) -> Option<&'p TExpr> {
        let (TExprKind::Local(local) | TExprKind::Move(local)) = &e.kind else {
            return Some(e);
        };
        let f = &self.prog.funcs[fi];
        if depth > 12
            || f.local_names
                .get(*local as usize)
                .is_some_and(|n| n.0.is_some())
        {
            return Some(e);
        }
        let mut found: Vec<&'p TExpr> = Vec::new();
        each(&f.body, &mut |x| {
            if let TExprKind::SetLocal(set, value) = &x.kind
                && set == local
            {
                found.push(value);
            }
        });
        match found.as_slice() {
            [value] => self.value_of(fi, value, depth + 1),
            _ => None,
        }
    }

    fn written(
        &self,
        fi: usize,
        e: &TExpr,
        depth: usize,
        then: &mut dyn FnMut(Vec<&TExpr>) -> Option<()>,
    ) -> Option<()> {
        if depth > 12 {
            return None;
        }
        match &e.kind {
            TExprKind::Local(local) | TExprKind::Move(local) => {
                let mut times = 0;
                let mut known = None;
                each(&self.prog.funcs[fi].body, &mut |x| {
                    if let TExprKind::SetLocal(set, value) = &x.kind
                        && set == local
                    {
                        times += 1;
                        if times == 1 {
                            known = self.written(fi, value, depth + 1, then);
                        }
                    }
                });
                if times == 1 { known } else { None }
            }
            _ => then(list(self.prog, e)?),
        }
    }

    /// A table of the program against the database's: that it is there, a
    /// column for each field, its type, and a field that is an `Option` where
    /// the column may be null. Columns the struct does not have are left.
    fn table(&self, t: &TableOf, db: &mut Describer, say: &mut dyn FnMut(Span, String)) {
        let quoted: Vec<String> = t
            .name
            .split('.')
            .map(|n| format!("\"{}\"", n.replace('"', "\"\"")))
            .collect();
        let mut say = |at: Span, message: String| say(at, of_database(&t.db, message));
        let columns = match db.describe(&format!("select * from {}", quoted.join("."))) {
            Ok(described) => described.columns,
            Err(why) => return say(t.at, why),
        };
        let Some(AdtKind::Struct { fields }) = self
            .prog
            .adts
            .iter()
            .find(|a| a.name == t.decl.name)
            .map(|a| &a.kind)
        else {
            return;
        };
        let names = derive::column_names(t.decl).unwrap_or_default();
        for ((field, (_, ty)), name) in t.decl.fields.iter().zip(fields).zip(&names) {
            let Some(c) = columns.iter().find(|c| c.name == *name) else {
                say(
                    field.span,
                    format!("the table `{}` has no column `{name}`", t.name),
                );
                continue;
            };
            if c.nullable == Some(true) && !self.is_option(*ty) {
                say(
                    field.span,
                    format!(
                        "the column `{name}` of the table `{}` may be null, and its field is not an `Option`",
                        t.name
                    ),
                );
            }
            let reads = self.reads_as(&field.ty, *ty);
            if !reads.fits(&c.ty.shape) {
                say(
                    field.span,
                    format!(
                        "the column `{name}` of the table `{}` is {}, which a row gives as {}, and its field is read as {}",
                        t.name,
                        shown(&c.ty),
                        given(&c.ty.shape),
                        reads.shown()
                    ),
                );
            }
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
                ("List" | "Array", [of]) => Some(Hole::List(Box::new(self.hole(*of)?))),
                _ => None,
            },
        }
    }

    /// `hole` as a moment, if it is one: a `Time` is an `Int` by its type here,
    /// and the call that makes the parameter, `part`, says which it was, as
    /// `std/db:Option.hole[Date] (Hole[std/db.Part])`.
    fn timed(&self, hole: Hole, part: &TExpr) -> Hole {
        // A value that is made in the hole is put in a local first.
        let mut part = part;
        while let TExprKind::Block(_, Some(last)) = &part.kind {
            part = last;
        }
        let TExprKind::Call(Callee::Func(f), _) = &part.kind else {
            return hole;
        };
        let name = self.prog.funcs[*f].name.split(" (").next().unwrap_or("");
        let Some(name) = name.strip_prefix("std/db:") else {
            return hole;
        };
        let of = match name.rsplit_once('[') {
            Some((_, of)) => of.trim_end_matches(']'),
            None => name.trim_end_matches(".hole"),
        };
        let Some(moment) = ["Time", "Date", "DateTime"].into_iter().find(|m| *m == of) else {
            return hole;
        };
        fn put(hole: Hole, moment: &'static str) -> Hole {
            match hole {
                Hole::List(of) => Hole::List(Box::new(put(*of, moment))),
                _ => Hole::Moment(moment),
            }
        }
        put(hole, moment)
    }

    /// What a value of the type that is written `written` is read from. `ty` is
    /// the same type with each newtype as what it wraps, so that a `Time`,
    /// which is read from text, is an `Int` there.
    fn reads_as(&self, written: &TypeExpr, ty: Ty) -> Reads {
        let TypeExpr::Named(name, args, _) = written else {
            return self.reads(ty);
        };
        match (name.as_str(), args.as_slice()) {
            ("Time", []) => return Reads::Moment("Time"),
            ("Date", []) => return Reads::Moment("Date"),
            ("DateTime", []) => return Reads::Moment("DateTime"),
            ("Option" | "PII" | "Secret" | "List" | "Array", [of]) => {
                if let Some(inner) = self.arg(ty, 0) {
                    let of = self.reads_as(of, inner);
                    return match name.as_str() {
                        "List" | "Array" => Reads::List(Box::new(of)),
                        _ => of,
                    };
                }
            }
            _ => {}
        }
        match self.newtypes.get(name.as_str()) {
            Some(false) => Reads::Unknown,
            _ => self.reads(ty),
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
                    ("List" | "Array", [of]) => Reads::List(Box::new(self.reads(*of))),
                    // (Bytes come as base64, which is text.)
                    ("Bytes", _) => Reads::Unknown,
                    _ => Reads::Unknown,
                }
            }
            _ => Reads::Unknown,
        }
    }

    /// The columns a row of type `ty` is read from; `None` for a type that
    /// does not derive `Row`, which reads one column.
    fn columns(&self, ty: Ty) -> Option<Vec<Field>> {
        let TyKind::Adt(i, _) = self.prog.types.kind(ty) else {
            return None;
        };
        let adt = &self.prog.adts[*i];
        let AdtKind::Struct { fields } = &adt.kind else {
            return None;
        };
        let decl = self.structs.get(&adt.name)?;
        let names = derive::column_names(decl).ok()?;
        Some(
            fields
                .iter()
                .zip(names)
                .zip(&decl.fields)
                .map(|(((_, ty), key), field)| Field {
                    key,
                    reads: self.reads_as(&field.ty, *ty),
                    optional: self.is_option(*ty),
                })
                .collect(),
        )
    }
}
