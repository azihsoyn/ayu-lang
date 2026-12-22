//! `ayu diff --inputs`: the functions whose two versions the solver could
//! not compare, run on generated inputs instead (SPEC §7.1, behavioral
//! diff). The old version of each is put beside the new one, as
//! `<name>_before`, and the new one says `same as <name>_before`: `ayu
//! test`'s test of a `same as` then calls both with 100 inputs its
//! `requires` allows, made from the parameters' types, and shows the
//! smallest one on which they differ.
//!
//! A function the old version calls is the new one's, as `ayu diff` takes
//! a callee whose contract is the same to be the same function: each
//! function is compared for what its own body does.
//!
//! With `--from`, each is also compared on the arguments the tests of other
//! programs call it with ([`record`]), or that a run's recording calls it
//! with, replayed on the new version ([`record_replayed`]): each recorded
//! call is a test of its own that the two versions give the same. The
//! values of a call from a recording are never shown.

use std::collections::HashMap;
use std::path::PathBuf;

use crate::ast::{
    Attribute, Contract, ContractKind, Expr, ExprKind, FnDecl, Item, Program, TypeExpr,
};

/// What the inputs said of one function.
#[derive(Debug, Clone, PartialEq)]
pub enum Outcome {
    /// The two versions gave the same result for each of these inputs.
    Same { inputs: u64 },
    /// They did not: the failure, and the smallest inputs.
    Different {
        failure: String,
        inputs: Vec<String>,
    },
    /// Not run, and why.
    NotRun(String),
}

/// One function and what its inputs said.
#[derive(Debug, Clone, PartialEq)]
pub struct Found {
    /// As the package writes it: `number`.
    pub func: String,
    pub outcome: Outcome,
    /// Whether the inputs are those its calls were recorded with (see
    /// [`record`]), not generated ones.
    pub recorded: bool,
}

impl Found {
    /// One line, as `ayu diff --inputs` prints it.
    pub fn describe(&self) -> String {
        let f = &self.func;
        let (kind, of) = if self.recorded {
            ("recorded ", "recorded inputs ")
        } else {
            ("", "")
        };
        match &self.outcome {
            Outcome::Same { inputs } => {
                format!("inputs: '{f}': the same on {inputs} {kind}inputs")
            }
            Outcome::Different { failure, inputs } => {
                let first = failure.lines().next().unwrap_or("");
                if inputs.is_empty() {
                    format!("inputs: '{f}': different: {first}")
                } else {
                    format!(
                        "inputs: '{f}': different for {kind}{}: {first}",
                        inputs.join(", ")
                    )
                }
            }
            Outcome::NotRun(why) => format!("inputs: '{f}': {of}not run: {why}"),
        }
    }
}

/// One recorded call of a function: each argument as a program writes it,
/// and, if it was recorded on a replay of a run's recording ([`record_replayed`]),
/// which recording and which of the calls of the function recorded there
/// (from 1). The values of such a call are never shown: a recording of a
/// real run may hold personal data.
#[derive(Debug, Clone, PartialEq)]
pub struct Call {
    pub args: Vec<String>,
    pub from: Option<(String, usize)>,
}

/// The calls recorded for each function (as its package writes it).
pub type Recorded = HashMap<String, Vec<Call>>;

/// The most recorded calls of one function that are compared.
pub const RECORDED_KEPT: usize = 50;

/// Whether the calls of `f` can be recorded and compared: as a `same as`
/// test can call it (see `add_same_as_tests`), with arguments a program can
/// write (`Arbitrary`'s `written`).
fn recordable(f: &FnDecl, own: &std::collections::HashSet<String>) -> bool {
    f.generics.is_empty()
        && f.effects.is_empty()
        && f.params.iter().all(|p| {
            p.name.starts_with(|c: char| c.is_ascii_lowercase())
                && crate::generated_type(&p.ty, own)
        })
}

/// `program` with each of the functions `names` of `package` that can be
/// recorded made to give its arguments' text to the host first
/// (`gen_record`), and those functions, by the number each gives; `None` if
/// it has none of them.
fn with_recording(
    program: &Program,
    package: &str,
    names: &[String],
) -> Result<Option<(Program, Vec<String>)>, String> {
    let own = crate::arbitrary_types(program);
    let fns = functions(program, package);
    let mut targets: Vec<String> = names
        .iter()
        .filter(|n| fns.get(n.as_str()).is_some_and(|f| recordable(f, &own)))
        .cloned()
        .collect();
    targets.sort();
    targets.dedup();
    if targets.is_empty() {
        return Ok(None);
    }
    let mut program = program.clone();
    for item in program.items.iter_mut() {
        let Item::Fn(f) = item else { continue };
        if f.package != package || f.owner.is_some() || f.prelude || f.test.is_some() {
            continue;
        }
        let name = short(package, &f.name).to_string();
        if let Some(i) = targets.iter().position(|t| *t == name) {
            record_calls(f, i)?;
        }
    }
    Ok(Some((program, targets)))
}

/// Keeps the calls a run recorded (each its function's number, then its
/// arguments) in `into`: at most [`RECORDED_KEPT`] of each function, each
/// once. `from` is the recording replayed, if it was one.
fn keep(into: &mut Recorded, targets: &[String], calls: Vec<Vec<String>>, from: Option<&str>) {
    let mut nth: HashMap<usize, usize> = HashMap::new();
    for call in calls {
        let Some((f, args)) = call.split_first() else {
            continue;
        };
        let Some((i, t)) = f
            .parse::<usize>()
            .ok()
            .and_then(|i| Some((i, targets.get(i)?)))
        else {
            continue;
        };
        let n = nth.entry(i).or_insert(0);
        *n += 1;
        let kept = into.entry(t.to_string()).or_default();
        if kept.len() < RECORDED_KEPT && !kept.iter().any(|k| k.args == args) {
            kept.push(Call {
                args: args.to_vec(),
                from: from.map(|r| (r.to_string(), *n)),
            });
        }
    }
}

/// Records the arguments the tests of `program` call the functions `names`
/// of `package` with, into `into` (see [`keep`]). `program` is loaded with
/// the package's new version, and `files` are its source files. Each
/// function is made to give its arguments' text to the host first
/// (`gen_record`), which is how they are recorded; a run of `ayu test` or
/// `ayu run` records nothing. A program that has none of the functions is
/// not run.
pub fn record(
    program: &Program,
    files: &[PathBuf],
    package: &str,
    names: &[String],
    into: &mut Recorded,
) -> Result<(), String> {
    let Some((program, targets)) = with_recording(program, package, names)? else {
        return Ok(());
    };
    let typed = crate::on_compiler_stack(|| {
        crate::check_program(program, crate::Mode::Test, files, Default::default())
    })
    .map_err(|e| crate::package::describe(files, &e))?;
    let wasm = crate::generate_tests(&typed);
    for r in crate::runtime::run_tests(&wasm, "") {
        keep(into, &targets, r.recorded, None);
    }
    Ok(())
}

/// Records the arguments the functions `names` of `package` are called
/// with when `recording`, a run's recording (`ayu run --record`), is
/// replayed on `program`, the new version, as `ayu replay --against` replays
/// it: with the recorded answers only, nothing real touched, up to the first
/// call it has no answer for. The calls are kept as [`record`] keeps them,
/// with the recording they came from, so that their values are never shown.
pub fn record_replayed(
    recording: &std::path::Path,
    program: &Program,
    files: &[PathBuf],
    package: &str,
    names: &[String],
    into: &mut Recorded,
) -> Result<(), String> {
    let Some((program, targets)) = with_recording(program, package, names)? else {
        return Ok(());
    };
    let typed = crate::on_compiler_stack(|| {
        crate::check_program(program, crate::Mode::Build, files, Default::default())
    })
    .map_err(|e| crate::package::describe(files, &e))?;
    // With the hooks a recording's module has, as `--against` builds it.
    let options = crate::codegen::Options {
        record: true,
        trace: true,
        ..crate::codegen::Options::default()
    };
    let module = crate::generate_with(&typed, options);
    let host = crate::counterfactual::host_against(recording, &module)?;
    let name = recording.display().to_string();
    keep(into, &targets, host.inputs.recorded, Some(&name));
    Ok(())
}

/// Puts at the start of `f` the recording of its calls, as function number
/// `i`: `if gen_wants_record(i) { gen_record(i, [a.written(), b.written()]) }`.
fn record_calls(f: &mut FnDecl, i: usize) -> Result<(), String> {
    let args: Vec<String> = f
        .params
        .iter()
        .map(|p| format!("{}.written()", p.name))
        .collect();
    let src = format!(
        "fn recording() {{\n  if gen_wants_record({i}) {{\n    gen_record({i}, [{}])\n  }}\n}}\n",
        args.join(", ")
    );
    let span = f.span;
    let mut first = parsed_body(&src, span).ok_or_else(|| format!("cannot record {}", f.name))?;
    first.span = span;
    let body = std::mem::replace(
        &mut f.body,
        Expr {
            kind: ExprKind::Unit,
            span,
        },
    );
    f.body = Expr {
        kind: ExprKind::Block(crate::ast::Block {
            stmts: vec![crate::ast::Stmt::Expr(first)],
            tail: Some(Box::new(body)),
            span,
        }),
        span,
    };
    Ok(())
}

/// The body of the one function of `src`, each part of it at `at`.
fn parsed_body(src: &str, at: crate::error::Span) -> Option<Expr> {
    let mut tokens = crate::lexer::lex(src).ok()?;
    for t in &mut tokens {
        t.span = at;
    }
    let program = crate::parser::parse(tokens, src).ok()?;
    match program.items.into_iter().next()? {
        Item::Fn(f) => Some(f.body),
        _ => None,
    }
}

/// The arguments of a recorded call, each as a program writes it, parsed;
/// `None` if one does not parse.
fn parsed_args(call: &[String], at: crate::error::Span) -> Option<Vec<Expr>> {
    let src = format!("fn recorded() {{\n  recorded({})\n}}\n", call.join(", "));
    let body = parsed_body(&src, at)?;
    let ExprKind::Block(b) = body.kind else {
        return None;
    };
    let ExprKind::Call(_, args) = b.tail?.kind else {
        return None;
    };
    (args.len() == call.len()).then_some(args)
}

/// The function as written, without where: two versions that differ only
/// in the lines around them are the same.
fn written(f: &FnDecl) -> String {
    let text = format!(
        "{:?}",
        (&f.params, &f.ret, &f.effects, &f.contracts, &f.body)
    );
    // `Span { line: 3, col: 4, file: 0 }`, each, left out.
    let mut out = String::with_capacity(text.len());
    let mut rest = text.as_str();
    while let Some(i) = rest.find("Span { ") {
        out.push_str(&rest[..i]);
        rest = &rest[i..];
        match rest.find('}') {
            Some(j) => rest = &rest[j + 1..],
            None => break,
        }
    }
    out.push_str(rest);
    out
}

/// The functions of `package` (the main package when empty) that are not
/// methods or tests, by the name the package writes.
fn functions<'a>(p: &'a Program, package: &str) -> HashMap<String, &'a FnDecl> {
    p.items
        .iter()
        .filter_map(|item| match item {
            Item::Fn(f)
                if f.package == package && !f.prelude && f.owner.is_none() && f.test.is_none() =>
            {
                Some((short(package, &f.name).to_string(), f))
            }
            _ => None,
        })
        .collect()
}

/// `std/json:number` (or `std/json.parse`) as its package writes it.
fn short<'a>(package: &str, name: &'a str) -> &'a str {
    if package.is_empty() {
        return name;
    }
    name.strip_prefix(package)
        .and_then(|n| n.strip_prefix(['.', ':']))
        .unwrap_or(name)
}

/// The name of the old version of `full` beside the new one: private to
/// its package.
fn before(package: &str, short: &str) -> String {
    if package.is_empty() {
        format!("{short}_before")
    } else {
        format!("{package}:{short}_before")
    }
}

/// Of `names` (each as the package writes it), those whose text differs
/// between the two versions, run on generated inputs. `old` and `new` are
/// the two versions of a program, loaded; `package` is the package of the
/// functions (empty for the main package), and `files` the new program's
/// source files. A name one version does not have, or whose text is the
/// same in both, is left out: there is nothing to compare. A function with
/// `recorded` calls is compared on those too, each call in a test of its
/// own, and found once more, for them.
pub fn compare(
    old: &Program,
    new: &Program,
    files: &[PathBuf],
    package: &str,
    names: &[String],
    recorded: &Recorded,
) -> Vec<Found> {
    let (olds, news) = (functions(old, package), functions(new, package));
    let targets: Vec<&str> = names
        .iter()
        .map(String::as_str)
        .filter(|n| match (olds.get(*n), news.get(*n)) {
            (Some(o), Some(n)) => written(o) != written(n),
            _ => false,
        })
        .collect();
    if targets.is_empty() {
        return Vec::new();
    }
    // All of them in one build; if that does not compile (an old version
    // calls what the new one no longer has), each in a build of its own,
    // and then without its recorded calls.
    let none = Recorded::new();
    let first_line = |e: &str| e.lines().next().unwrap_or("").to_string();
    match run(new, &olds, package, &targets, files, recorded) {
        Ok(found) => found,
        Err(_) => targets
            .iter()
            .flat_map(|t| match run(new, &olds, package, &[t], files, recorded) {
                Ok(found) => found,
                Err(with) => match run(new, &olds, package, &[t], files, &none) {
                    Ok(mut found) => {
                        found.push(Found {
                            func: t.to_string(),
                            outcome: Outcome::NotRun(format!(
                                "they do not compile: {}",
                                first_line(&with)
                            )),
                            recorded: true,
                        });
                        found
                    }
                    Err(e) => vec![Found {
                        func: t.to_string(),
                        outcome: Outcome::NotRun(format!(
                            "the old version does not compile beside the new one: {}",
                            first_line(&e)
                        )),
                        recorded: false,
                    }],
                },
            })
            .collect(),
    }
}

/// A test, in the main package, named `name`, whose body is `body`.
fn test_fn(name: String, body: Expr) -> Item {
    let span = body.span;
    Item::Fn(FnDecl {
        prelude: false,
        attrs: Vec::new(),
        package: String::new(),
        name: format!("test {name:?}"),
        generics: Vec::new(),
        bounds: Vec::new(),
        owner: None,
        effect_params: Vec::new(),
        public: false,
        params: Vec::new(),
        ret: None,
        effects: Vec::new(),
        contracts: Vec::new(),
        test: Some(name),
        cases: Vec::new(),
        case_of: None,
        body,
        span,
    })
}

/// A recorded call's test, by its name: how its inputs are shown, and
/// whether they came from a recording (and are not shown).
type Made = (String, Vec<String>, bool);

/// For each recorded call of the targets, a test that the two versions
/// give the same for it: `assert(number_before(s, 0) == number(s, 0))`.
/// Returns each target's calls that parse, as the tests name them.
fn add_recorded_tests(
    program: &mut Program,
    new: &Program,
    package: &str,
    targets: &[&str],
    recorded: &Recorded,
) -> HashMap<String, Vec<Made>> {
    let news = functions(new, package);
    let mut made = HashMap::new();
    for t in targets {
        let (Some(calls), Some(f)) = (recorded.get(*t), news.get(*t)) else {
            continue;
        };
        let span = f.span;
        let at = |kind| Expr { kind, span };
        let mut tests = Vec::new();
        for (k, call) in calls.iter().enumerate() {
            let Some(args) = parsed_args(&call.args, span) else {
                continue;
            };
            // A labelled parameter's argument is passed with its label.
            let args: Vec<Expr> = args
                .into_iter()
                .zip(&f.params)
                .map(|(a, p)| match p.labelled {
                    true => at(ExprKind::Labelled(p.name.clone(), Box::new(a))),
                    false => a,
                })
                .collect();
            let name = format!("recorded {t} {k}");
            let compared = at(ExprKind::Binary(
                crate::ast::BinOp::Eq,
                Box::new(at(ExprKind::Call(before(package, t), args.clone()))),
                Box::new(at(ExprKind::Call(f.name.clone(), args))),
            ));
            program.items.push(test_fn(
                name.clone(),
                at(ExprKind::Call("assert".into(), vec![compared])),
            ));
            let shown = match &call.from {
                Some((rec, n)) => vec![format!("call {n} of {rec} (not shown)")],
                None => f
                    .params
                    .iter()
                    .zip(&call.args)
                    .map(|(p, a)| format!("{} = {a}", p.name))
                    .collect(),
            };
            tests.push((name, shown, call.from.is_some()));
        }
        made.insert(t.to_string(), tests);
    }
    made
}

/// The new program with the old version of each target beside it and a
/// `same as` on it, tested; or why it did not compile.
fn run(
    new: &Program,
    olds: &HashMap<String, &FnDecl>,
    package: &str,
    targets: &[&str],
    files: &[PathBuf],
    recorded: &Recorded,
) -> Result<Vec<Found>, String> {
    let mut program = new.clone();
    // Only the tests made here run.
    program
        .items
        .retain(|item| !matches!(item, Item::Fn(f) if f.test.is_some()));
    for item in program.items.iter_mut() {
        let Item::Fn(f) = item else { continue };
        if f.package != package || f.owner.is_some() || f.prelude {
            continue;
        }
        let name = short(package, &f.name);
        if !targets.contains(&name) {
            continue;
        }
        // As the package writes it; the copy has the full name.
        let other = format!("{name}_before");
        f.contracts.retain(|c| c.kind != ContractKind::Same);
        f.contracts.push(Contract {
            kind: ContractKind::Same,
            expr: Expr {
                kind: ExprKind::Var(other.clone()),
                span: f.span,
            },
            text: other,
            span: f.span,
            visible_params: None,
        });
        f.attrs.push(Attribute {
            name: crate::parser::SAME_AS_TESTED_ATTR.to_string(),
            args: Vec::new(),
            span: f.span,
        });
    }
    let results: Vec<&crate::ast::TypeExpr> = targets
        .iter()
        .filter_map(|t| olds[*t].ret.as_ref())
        .collect();
    give_eq(&mut program, package, &results);
    for t in targets {
        let mut old = olds[*t].clone();
        old.name = before(package, t);
        old.public = false;
        old.contracts.retain(|c| c.kind != ContractKind::Same);
        program.items.push(Item::Fn(old));
    }
    let made = add_recorded_tests(&mut program, new, package, targets, recorded);
    let typed = crate::on_compiler_stack(|| {
        crate::check_program(program, crate::Mode::Test, files, Default::default())
    })
    .map_err(|e| crate::package::describe(files, &e))?;
    let wasm = crate::generate_tests(&typed);
    let results = crate::runtime::run_tests(&wasm, "");
    // On the recorded calls: the first that differs, in the order recorded.
    let on_recorded = targets.iter().filter_map(|t| {
        let tests = made.get(*t)?;
        let outcome = if tests.is_empty() {
            Outcome::NotRun("their text does not parse".into())
        } else {
            let failed = tests.iter().find_map(|(name, shown, hidden)| {
                let r = results.iter().find(|r| &r.name == name)?;
                let failure = r.failure.clone()?;
                // A failure may say the values (an index, a message).
                let failure = match hidden {
                    true => "the two versions differ on it (the failure is not shown either)"
                        .to_string(),
                    false => failure,
                };
                Some((failure, shown))
            });
            match failed {
                Some((failure, shown)) => Outcome::Different {
                    failure,
                    inputs: shown.clone(),
                },
                None => Outcome::Same {
                    inputs: tests.len() as u64,
                },
            }
        };
        Some(Found {
            func: t.to_string(),
            outcome,
            recorded: true,
        })
    });
    let on_recorded: Vec<Found> = on_recorded.collect();
    Ok(targets
        .iter()
        .map(|t| {
            let full = news_name(new, package, t);
            let test = format!("same as {t}_before: {full}");
            let outcome = match results.iter().find(|r| r.name == test) {
                None => Outcome::NotRun(
                    "its parameters' types have no generated inputs (`Arbitrary`), or it is generic or has capabilities".into(),
                ),
                Some(r) => match &r.failure {
                    None => Outcome::Same {
                        inputs: r.generated.as_ref().map_or(0, |g| g.runs),
                    },
                    Some(failure) => Outcome::Different {
                        failure: failure.clone(),
                        inputs: r
                            .generated
                            .as_ref()
                            .map(|g| g.inputs.clone())
                            .unwrap_or_default(),
                    },
                },
            };
            Found {
                func: t.to_string(),
                outcome,
                recorded: false,
            }
        })
        .chain(on_recorded)
        .collect())
}

/// `derives Eq` on each type of `package` that the results are made of and
/// that has no `Eq`: a `same as` compares the two results with `==`, and a
/// package's own types need not be comparable for its callers (`std/json`'s
/// `Parsed`). The fields are compared as the derived `Eq` compares them; a
/// field that is a function has none, and the build then does not compile.
fn give_eq(program: &mut Program, package: &str, results: &[&TypeExpr]) {
    use std::collections::HashSet;
    fn names(t: &TypeExpr, out: &mut Vec<String>) {
        if let TypeExpr::Named(n, args, _) = t {
            out.push(n.clone());
            for a in args {
                names(a, out);
            }
        }
    }
    let mut todo = Vec::new();
    for t in results {
        names(t, &mut todo);
    }
    let has_impl: HashSet<String> = program
        .items
        .iter()
        .filter_map(|item| match item {
            Item::Impl(i) if i.trait_ref.as_ref().is_some_and(|r| r.name == "Eq") => {
                match &i.self_ty {
                    TypeExpr::Named(n, _, _) => Some(short(package, n).to_string()),
                    _ => None,
                }
            }
            _ => None,
        })
        .collect();
    let mut seen = HashSet::new();
    let mut wanted = Vec::new();
    while let Some(n) = todo.pop() {
        let n = short(package, &n).to_string();
        if !seen.insert(n.clone()) {
            continue;
        }
        for item in &program.items {
            let (name, item_package, derives, fields): (_, _, _, Vec<&TypeExpr>) = match item {
                Item::Struct(s) => (
                    &s.name,
                    &s.package,
                    &s.derives,
                    s.fields.iter().map(|f| &f.ty).collect(),
                ),
                Item::Enum(e) => (
                    &e.name,
                    &e.package,
                    &e.derives,
                    e.variants
                        .iter()
                        .flat_map(|v| v.fields.iter().map(|(_, t)| t))
                        .collect(),
                ),
                _ => continue,
            };
            if item_package != package || short(package, name) != n {
                continue;
            }
            for t in fields {
                names(t, &mut todo);
            }
            if !has_impl.contains(&n) && !derives.iter().any(|(d, _)| d == "Eq") {
                wanted.push(item.clone());
            }
        }
    }
    // The impls the parser derives for `derives Eq`, from the type as its
    // file wrote it, then named as loading the package names its items.
    let unqualified = |name: &str| short(package, name).to_string();
    for item in wanted {
        let made = match item {
            Item::Struct(mut s) => {
                s.name = unqualified(&s.name);
                s.derives = vec![("Eq".to_string(), s.span)];
                crate::derive::for_struct(&s, &HashMap::new(), None)
            }
            Item::Enum(mut e) => {
                e.name = unqualified(&e.name);
                for v in &mut e.variants {
                    v.name = unqualified(&v.name);
                }
                e.derives = vec![("Eq".to_string(), e.span)];
                crate::derive::for_enum(&e, &HashMap::new())
            }
            _ => continue,
        };
        // A type whose `Eq` cannot be derived (a field that is a function)
        // is left without one: the build says so.
        let Ok(made) = made else { continue };
        for mut item in made {
            if !package.is_empty() {
                crate::package::qualify(&mut item, package);
            }
            program.items.push(item);
        }
    }
}

/// The new version's full name of the function its package writes `t`.
fn news_name(new: &Program, package: &str, t: &str) -> String {
    functions(new, package)
        .get(t)
        .map_or_else(|| t.to_string(), |f| f.name.clone())
}
