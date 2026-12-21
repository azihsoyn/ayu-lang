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
}

impl Found {
    /// One line, as `ayu diff --inputs` prints it.
    pub fn describe(&self) -> String {
        let f = &self.func;
        match &self.outcome {
            Outcome::Same { inputs } => format!("inputs: '{f}': the same on {inputs} inputs"),
            Outcome::Different { failure, inputs } => {
                let first = failure.lines().next().unwrap_or("");
                if inputs.is_empty() {
                    format!("inputs: '{f}': different: {first}")
                } else {
                    format!(
                        "inputs: '{f}': different for {}: {first}",
                        inputs.join(", ")
                    )
                }
            }
            Outcome::NotRun(why) => format!("inputs: '{f}': not run: {why}"),
        }
    }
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
/// same in both, is left out: there is nothing to compare.
pub fn compare(
    old: &Program,
    new: &Program,
    files: &[PathBuf],
    package: &str,
    names: &[String],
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
    // calls what the new one no longer has), each in a build of its own.
    match run(new, &olds, package, &targets, files) {
        Ok(found) => found,
        Err(_) => targets
            .iter()
            .flat_map(|t| match run(new, &olds, package, &[t], files) {
                Ok(found) => found,
                Err(e) => vec![Found {
                    func: t.to_string(),
                    outcome: Outcome::NotRun(format!(
                        "the old version does not compile beside the new one: {}",
                        e.lines().next().unwrap_or("")
                    )),
                }],
            })
            .collect(),
    }
}

/// The new program with the old version of each target beside it and a
/// `same as` on it, tested; or why it did not compile.
fn run(
    new: &Program,
    olds: &HashMap<String, &FnDecl>,
    package: &str,
    targets: &[&str],
    files: &[PathBuf],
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
    let typed = crate::on_compiler_stack(|| {
        crate::check_program(program, crate::Mode::Test, files, Default::default())
    })
    .map_err(|e| crate::package::describe(files, &e))?;
    let wasm = crate::generate_tests(&typed);
    let results = crate::runtime::run_tests(&wasm, "");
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
            }
        })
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
