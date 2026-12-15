//! The mutants of `ayu test --mutate` (SPEC §12.2): small changes to a
//! program's code, each of which a good test should notice. A mutant is one
//! operator of one function written another way (`<` as `<=`, `+` as `-`,
//! `&&` as `||`, `true` as `false`, `!x` as `x`); the command builds the
//! program with it in place of the file's text and runs the tests that reach
//! the function. A mutant no test fails on is code the tests do not check.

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

/// The mutants of the file at `path`, as it reads now. None if it does not
/// parse (it was built, so a file of a later language version).
pub fn of_file(path: &Path) -> Vec<Mutant> {
    let Ok(src) = crate::sources::read(path) else {
        return Vec::new();
    };
    let Ok(tokens) = crate::lexer::lex(&src) else {
        return Vec::new();
    };
    match crate::parser::parse(tokens.clone(), &src) {
        Ok(program) => mutants(&src, &tokens, &program.items),
        Err(_) => Vec::new(),
    }
}

/// What became of a mutant.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Outcome {
    /// A test failed on it: the tests check this code.
    Killed(String),
    /// Every test it reaches passed.
    Survived(Vec<String>),
    /// No test's code changed: it builds to the same functions, or no test
    /// reaches it.
    Unreached,
    /// It did not compile (`-` between two strings, say).
    NotBuilt,
}

/// Builds the package at `path` with `mutant` in `file`, and runs the tests
/// whose code it changed, each cut off at `max_work` instructions. `before`
/// is each test's fingerprint without it.
#[cfg(feature = "runner")]
pub fn try_one(
    path: &Path,
    file: &Path,
    mutant: &Mutant,
    before: &std::collections::HashMap<String, Option<[u8; 32]>>,
    options: &crate::runtime::TestOptions,
) -> Outcome {
    let Ok(src) = crate::sources::read(file) else {
        return Outcome::NotBuilt;
    };
    let held = crate::sources::held(file);
    crate::sources::hold(file, mutant.apply(&src));
    let mut files = Vec::new();
    let built = crate::check_path_with(path, crate::Mode::Test, &mut files, |p| {
        crate::std_proofs::apply(p);
    });
    match held {
        Some(text) => crate::sources::hold(file, text),
        None => crate::sources::release(file),
    }
    let Ok(program) = built else {
        return Outcome::NotBuilt;
    };
    let wasm = crate::generate_tests(&program);
    let reached: Vec<String> = crate::runtime::fingerprints(&wasm)
        .into_iter()
        .filter(|(name, print)| print.is_none() || before.get(name) != Some(print))
        .map(|(name, _)| name)
        .collect();
    if reached.is_empty() {
        return Outcome::Unreached;
    }
    let results = crate::runtime::run_tests_with(
        &wasm,
        "",
        crate::runtime::TestOptions {
            only: Some(reached.clone()),
            kept: None,
            ..options.clone()
        },
    );
    match results.iter().find(|r| r.failure.is_some()) {
        Some(r) => Outcome::Killed(r.name.clone()),
        None => Outcome::Survived(reached),
    }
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
