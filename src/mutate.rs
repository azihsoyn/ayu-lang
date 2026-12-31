//! The mutants of `ayu test --mutate` (SPEC §12.2): small changes to a
//! program's code, each of which a good test should notice. A mutant is one
//! operator of one function written another way (`<` as `<=`, `+` as `-`,
//! `&&` as `||`, `true` as `false`, `!x` as `x`); the command builds the
//! program once with every mutant in it behind a switch ([`plant`]), and runs
//! each with the tests that reach its code ([`try_all`]). A mutant no test
//! fails on is code the tests do not check.

use crate::ast::{BinOp, Expr, ExprKind, Item, UnOp};
use crate::error::Span;
use crate::lexer::{Tok, Token};
use std::collections::HashSet;
use std::path::{Path, PathBuf};

/// One change to a file's text.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Mutant {
    /// The function it is in.
    pub function: String,
    pub line: usize,
    pub col: usize,
    /// The bytes of the file it replaces.
    pub start: usize,
    pub end: usize,
    /// What was written there, and what the mutant writes instead.
    pub from: &'static str,
    pub to: &'static str,
}

impl Mutant {
    /// The file's text with this mutant in it.
    pub fn apply(&self, src: &str) -> String {
        format!("{}{}{}", &src[..self.start], self.to, &src[self.end..])
    }
}

/// What a binary operator is changed to: its boundary or its opposite.
fn swapped(op: BinOp) -> &'static str {
    match op {
        BinOp::Lt => "<=",
        BinOp::Le => "<",
        BinOp::Gt => ">=",
        BinOp::Ge => ">",
        BinOp::Eq => "!=",
        BinOp::Ne => "==",
        BinOp::Add => "-",
        BinOp::Sub => "+",
        BinOp::Mul => "/",
        BinOp::Div => "*",
        BinOp::Rem => "*",
        BinOp::And => "||",
        BinOp::Or => "&&",
    }
}

fn token_of(op: BinOp) -> Tok {
    match op {
        BinOp::Lt => Tok::Lt,
        BinOp::Le => Tok::Le,
        BinOp::Gt => Tok::Gt,
        BinOp::Ge => Tok::Ge,
        BinOp::Eq => Tok::EqEq,
        BinOp::Ne => Tok::NotEq,
        BinOp::Add => Tok::Plus,
        BinOp::Sub => Tok::Minus,
        BinOp::Mul => Tok::Star,
        BinOp::Div => Tok::Slash,
        BinOp::Rem => Tok::Percent,
        BinOp::And => Tok::AndAnd,
        BinOp::Or => Tok::OrOr,
    }
}

fn at(s: Span) -> (usize, usize) {
    (s.line, s.col)
}

/// The mutants of a file: those of its functions' bodies, not of its tests,
/// benchmarks or contracts. `tokens` and `items` are the file's, lexed and
/// parsed from `src`.
pub fn mutants(src: &str, tokens: &[Token], items: &[Item]) -> Vec<Mutant> {
    let mut out = Vec::new();
    for item in items {
        let Item::Fn(f) = item else { continue };
        if f.test.is_some() || f.prelude {
            continue;
        }
        let name = f.name.clone();
        // A loop's invariants are contracts too: they say what is proved,
        // and changing one changes no run.
        let mut contracts = HashSet::new();
        crate::budget::walk(&f.body, &mut |e| {
            if let ExprKind::While(_, ks, _) = &e.kind {
                for k in ks {
                    crate::budget::walk(&k.expr, &mut |x| {
                        contracts.insert(at(x.span));
                    });
                }
            }
        });
        crate::budget::walk(&f.body, &mut |e| {
            if contracts.contains(&at(e.span)) {
                return;
            }
            if let Some(m) = mutant(src, tokens, e) {
                out.push(Mutant {
                    function: name.clone(),
                    ..m
                });
            }
        });
    }
    out.sort_by_key(|m| m.start);
    out.dedup_by_key(|m| m.start);
    out
}

fn mutant(src: &str, tokens: &[Token], e: &Expr) -> Option<Mutant> {
    let found = |t: &Token, from: &'static str, to: &'static str| {
        (&src[t.start..t.end] == from).then(|| Mutant {
            function: String::new(),
            line: t.span.line,
            col: t.span.col,
            start: t.start,
            end: t.end,
            from,
            to,
        })
    };
    match &e.kind {
        ExprKind::Binary(op, a, b) => {
            // `x += v`, whose operator is where the expression is.
            if let Some(t) = tokens
                .iter()
                .find(|t| at(t.span) == at(e.span) && t.tok == Tok::AssignOp(*op))
            {
                let (from, to) = match op {
                    BinOp::Add => ("+=", "-="),
                    BinOp::Sub => ("-=", "+="),
                    BinOp::Mul => ("*=", "/="),
                    BinOp::Div => ("/=", "*="),
                    BinOp::Rem => ("%=", "*="),
                    _ => return None,
                };
                return found(t, from, to);
            }
            // The operator is the last of its kind between the two sides.
            let want = token_of(*op);
            let t = tokens
                .iter()
                .filter(|t| at(t.span) >= at(a.span) && at(t.span) < at(b.span))
                .rfind(|t| t.tok == want)?;
            found(t, op.symbol(), swapped(*op))
        }
        ExprKind::Bool(b) => {
            let t = tokens.iter().find(|t| at(t.span) == at(e.span))?;
            if *b {
                found(t, "true", "false")
            } else {
                found(t, "false", "true")
            }
        }
        ExprKind::Unary(UnOp::Not, _) => {
            let t = tokens
                .iter()
                .find(|t| at(t.span) == at(e.span) && t.tok == Tok::Bang)?;
            found(t, "!", "")
        }
        _ => None,
    }
}

/// The operator a mutant of `op` writes ([`swapped`], as an operator).
fn swapped_op(op: BinOp) -> BinOp {
    match op {
        BinOp::Lt => BinOp::Le,
        BinOp::Le => BinOp::Lt,
        BinOp::Gt => BinOp::Ge,
        BinOp::Ge => BinOp::Gt,
        BinOp::Eq => BinOp::Ne,
        BinOp::Ne => BinOp::Eq,
        BinOp::Add => BinOp::Sub,
        BinOp::Sub => BinOp::Add,
        BinOp::Mul => BinOp::Div,
        BinOp::Div => BinOp::Mul,
        BinOp::Rem => BinOp::Mul,
        BinOp::And => BinOp::Or,
        BinOp::Or => BinOp::And,
    }
}

/// One mutant written into the program as a site: `?mutant(k)` chooses it
/// at run time (mutant schemata), so one build tries them all.
#[derive(Debug, Clone)]
pub struct Site {
    pub file: PathBuf,
    pub mutant: Mutant,
    /// Where the expression it changes is, which a type error names.
    pub span: Span,
}

/// Writes each mutant of the functions in `own` (files of `files`, by
/// index) into `program` as a site, numbered in the order of the result,
/// less those at the spans in `skip` (whose mutant did not type-check).
/// Each operand is evaluated once, as written: `a < b` becomes
/// `{ let l = a; let r = b; if ?mutant(k) { l <= r } else { l < r } }`,
/// `a && b` becomes `{ let l = a; if l == !?mutant(k) { b } else { l } }`
/// (so `b` is still only evaluated when the operator would), `!x` becomes
/// `x == ?mutant(k)` and `true` becomes `!?mutant(k)`.
pub fn plant(
    program: &mut crate::ast::Program,
    files: &[PathBuf],
    own: &[PathBuf],
    skip: &HashSet<Span>,
) -> Vec<Site> {
    let mut sites = Vec::new();
    for (fi, file) in files.iter().enumerate() {
        if !own.contains(file) {
            continue;
        }
        let Ok(src) = crate::sources::read(file) else {
            continue;
        };
        let Ok(tokens) = crate::lexer::lex(&src) else {
            continue;
        };
        let fi = fi as u32;
        for item in &mut program.items {
            let Item::Fn(f) = item else { continue };
            if f.test.is_some() || f.prelude || f.span.file != fi {
                continue;
            }
            let mut contracts = HashSet::new();
            crate::budget::walk(&f.body, &mut |e| {
                if let ExprKind::While(_, ks, _) = &e.kind {
                    for k in ks {
                        crate::budget::walk(&k.expr, &mut |x| {
                            contracts.insert(at(x.span));
                        });
                    }
                }
            });
            // As written in the file: a package qualifies its names (`otelview:clamp`).
            let name = f.name.rsplit(':').next().unwrap_or(&f.name).to_string();
            let mut planted = HashSet::new();
            f.body.walk_mut(&mut |e| {
                if e.span.file != fi || contracts.contains(&at(e.span)) || skip.contains(&e.span) {
                    return;
                }
                let Some(m) = mutant(&src, &tokens, e) else {
                    return;
                };
                if !planted.insert(m.start) {
                    return;
                }
                let k = sites.len();
                sites.push(Site {
                    file: file.clone(),
                    mutant: Mutant {
                        function: name.clone(),
                        ..m
                    },
                    span: e.span,
                });
                *e = schema(std::mem::replace(e, unit(e.span)), k as i64);
            });
        }
    }
    sites
}

fn unit(span: Span) -> Expr {
    Expr {
        kind: ExprKind::Unit,
        span,
    }
}

/// `e` with its mutant chosen by `?mutant(k)` (see [`plant`]).
fn schema(e: Expr, k: i64) -> Expr {
    use crate::ast::{Block, Stmt};
    let span = e.span;
    let ex = |kind| Expr { kind, span };
    let chosen = || ex(ExprKind::Call("?mutant".into(), vec![ex(ExprKind::Int(k))]));
    let var = |n: &str| ex(ExprKind::Var(n.into()));
    let bind = |name: &str, value: Expr| Stmt::Let {
        name: name.into(),
        mutable: false,
        ty: None,
        value,
        span,
    };
    let block = |stmts: Vec<Stmt>, tail: Expr| Block {
        stmts,
        tail: Some(Box::new(tail)),
        span,
    };
    let (l, r) = (format!("?mutant_l{k}"), format!("?mutant_r{k}"));
    match e.kind {
        ExprKind::Binary(op @ (BinOp::And | BinOp::Or), a, b) => {
            // `&&`: `b` when `a` is true, else `a`; `||` the other way.
            let want = ex(ExprKind::Unary(UnOp::Not, Box::new(chosen())));
            let want = if op == BinOp::And { want } else { chosen() };
            let test = ex(ExprKind::Binary(
                BinOp::Eq,
                Box::new(var(&l)),
                Box::new(want),
            ));
            let pick = ex(ExprKind::If(
                Box::new(test),
                block(Vec::new(), *b),
                Some(Box::new(var(&l))),
            ));
            ex(ExprKind::Block(block(vec![bind(&l, *a)], pick)))
        }
        ExprKind::Binary(op, a, b) => {
            let with = |o| ex(ExprKind::Binary(o, Box::new(var(&l)), Box::new(var(&r))));
            let pick = ex(ExprKind::If(
                Box::new(chosen()),
                block(Vec::new(), with(swapped_op(op))),
                Some(Box::new(with(op))),
            ));
            ex(ExprKind::Block(block(
                vec![bind(&l, *a), bind(&r, *b)],
                pick,
            )))
        }
        ExprKind::Unary(UnOp::Not, x) => ex(ExprKind::Binary(BinOp::Eq, x, Box::new(chosen()))),
        ExprKind::Bool(true) => ex(ExprKind::Unary(UnOp::Not, Box::new(chosen()))),
        ExprKind::Bool(false) => chosen(),
        kind => Expr { kind, span },
    }
}

/// The files whose code is mutated when the program or package at `path`
/// is tested: those under it (`files` is all a build read, the standard
/// packages too), the project's own packages among them, less test files.
pub fn own_files(path: &Path, files: &[PathBuf]) -> Vec<PathBuf> {
    let root = path.canonicalize().unwrap_or_else(|_| path.to_path_buf());
    files
        .iter()
        .filter(|f| {
            let f = f.canonicalize().unwrap_or_else(|_| f.to_path_buf());
            let inside = if root.is_dir() {
                f.starts_with(&root)
            } else {
                f == root
            };
            inside && !f.to_string_lossy().ends_with("_test.ayu")
        })
        .cloned()
        .collect()
}

/// What became of a mutant.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Outcome {
    /// A test failed on it: the tests check this code.
    Killed(String),
    /// Every test it reaches passed.
    Survived(Vec<String>),
    /// No test reaches its code.
    Unreached,
    /// It did not compile (`-` between two strings, say).
    NotBuilt,
}

/// Why `ayu test --mutate` could not try a package's mutants.
#[derive(Debug)]
pub enum Broken {
    /// It does not compile (with its sites in it), as the error says.
    NotBuilt(crate::error::CompileError, Vec<PathBuf>),
    /// This test fails on the code as it is.
    Failing(String),
}

/// Builds the package at `path` once with every mutant of its own files
/// in it as a site ([`plant`]), runs its tests (`only`, or all) on the code
/// as written to see which sites each reaches, then each site's mutant with
/// the tests that reach it, each cut off at ten times the most work a test
/// did. `wanted` picks the sites tried (`--in-diff`). A site whose mutant
/// does not type-check is left out and the package built again without it.
#[cfg(feature = "runner")]
pub fn try_all(
    path: &Path,
    only: Option<Vec<String>>,
    options: &crate::runtime::TestOptions,
    wanted: impl Fn(&Site) -> bool,
) -> Result<Vec<(Site, Outcome)>, Broken> {
    let mut skip = HashSet::new();
    let mut out = Vec::new();
    let (program, sites) = loop {
        let mut sites = Vec::new();
        let mut files = Vec::new();
        let built = crate::check_path_planted(
            path,
            crate::Mode::Test,
            &mut files,
            |p, read| {
                let own = own_files(path, read);
                sites = plant(p, read, &own, &skip);
            },
            |p| {
                crate::std_proofs::apply(p);
            },
        );
        match built {
            Ok(program) => break (program, sites),
            // A mutant that does not type-check (`-` between two strings,
            // say): the error is at its site.
            Err(e) => match sites.iter().find(|s| s.span == e.span) {
                Some(s) if skip.insert(s.span) => {
                    if wanted(s) {
                        out.push((s.clone(), Outcome::NotBuilt));
                    }
                }
                _ => return Err(Broken::NotBuilt(e, files)),
            },
        }
    };
    let wasm = crate::generate_tests(&program);
    let runner = crate::runtime::Runner::for_tests(&wasm);
    let base = crate::runtime::run_tests_on(
        &runner,
        &wasm,
        "",
        crate::runtime::TestOptions {
            only: only.clone(),
            kept: None,
            mutant: None,
            ..options.clone()
        },
    );
    if let Some(r) = base.iter().find(|r| r.failure.is_some()) {
        return Err(Broken::Failing(r.name.clone()));
    }
    let most = base.iter().filter_map(|r| r.work).max().unwrap_or(0);
    let options = crate::runtime::TestOptions {
        max_work: most.saturating_mul(10).clamp(1_000_000, options.max_work),
        kept: None,
        ..options.clone()
    };
    for (k, site) in sites.into_iter().enumerate() {
        if !wanted(&site) {
            continue;
        }
        let reaching: Vec<String> = base
            .iter()
            .filter(|r| {
                r.reached
                    .get(k / 64)
                    .is_some_and(|bits| bits >> (k % 64) & 1 == 1)
            })
            .map(|r| r.name.clone())
            .collect();
        if reaching.is_empty() {
            out.push((site, Outcome::Unreached));
            continue;
        }
        let results = crate::runtime::run_tests_on(
            &runner,
            &wasm,
            "",
            crate::runtime::TestOptions {
                only: Some(reaching.clone()),
                mutant: Some(k as u32),
                ..options.clone()
            },
        );
        let outcome = match results.iter().find(|r| r.failure.is_some()) {
            Some(r) => Outcome::Killed(r.name.clone()),
            None => Outcome::Survived(reaching),
        };
        out.push((site, outcome));
    }
    out.sort_by(|(a, _), (b, _)| (&a.file, a.mutant.start).cmp(&(&b.file, b.mutant.start)));
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn of(src: &str) -> Vec<(String, &'static str, &'static str, String)> {
        let tokens = crate::lexer::lex(src).unwrap();
        let program = crate::parser::parse(tokens.clone(), src).unwrap();
        mutants(src, &tokens, &program.items)
            .into_iter()
            .map(|m| (m.function.clone(), m.from, m.to, m.apply(src)))
            .collect()
    }

    #[test]
    fn each_operator_of_a_function_is_a_mutant() {
        let src = "fn f(a: Int, b: Int) -> Bool {\n  a + 1 < b && !(b == 0)\n}\n";
        let found: Vec<_> = of(src)
            .into_iter()
            .map(|(f, from, to, _)| (f, from, to))
            .collect();
        assert_eq!(
            found,
            vec![
                ("f".to_string(), "+", "-"),
                ("f".to_string(), "<", "<="),
                ("f".to_string(), "&&", "||"),
                ("f".to_string(), "!", ""),
                ("f".to_string(), "==", "!="),
            ]
        );
    }

    #[test]
    fn a_mutant_changes_only_its_operator() {
        let src = "fn f(a: Int) -> Int {\n  (a - 1) - (a - 2)\n}\n";
        let texts: Vec<_> = of(src).into_iter().map(|(_, _, _, t)| t).collect();
        assert_eq!(
            texts,
            vec![
                "fn f(a: Int) -> Int {\n  (a + 1) - (a - 2)\n}\n",
                "fn f(a: Int) -> Int {\n  (a - 1) + (a - 2)\n}\n",
                "fn f(a: Int) -> Int {\n  (a - 1) - (a + 2)\n}\n",
            ]
        );
    }

    #[test]
    fn tests_and_contracts_have_none() {
        let src = "fn f(n: Int) -> Int requires n >= 0 {\n  var i = 0\n  while i < n invariant i <= n {\n    i = i + 1\n  }\n  i\n}\n\ntest \"f\" {\n  assert(f(1) == 1)\n}\n";
        let found: Vec<_> = of(src)
            .into_iter()
            .map(|(_, from, to, _)| (from, to))
            .collect();
        assert_eq!(found, vec![("<", "<="), ("+", "-")]);
    }

    #[test]
    fn booleans_flip() {
        let src = "fn f() -> Bool {\n  true\n}\n";
        assert_eq!(of(src)[0].3, "fn f() -> Bool {\n  false\n}\n");
    }
}
