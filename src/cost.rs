//! `cost`: how the work of a call grows with the size of its input (SPEC
//! §7.1, `cost`). The type checker reads the clause with [`read`]; `ayu
//! test` measures it with a test of its own, which `assert_scales` (SPEC
//! §12.2) decides.

use crate::ast::{BinOp, Contract, ExprKind, FnDecl, Stmt, TypeExpr};
use crate::error::Span;

/// What a `cost` clause says.
#[derive(Debug, Clone, PartialEq)]
pub struct Cost {
    /// The prelude's `Growth` constructor: `GrowsLinear`.
    pub growth: &'static str,
    /// The parameter the size is of, by its place.
    pub param: usize,
    /// The size is the parameter's `len()`, not the parameter itself.
    pub len: bool,
}

/// Reads a function's `cost` clause, or says why it cannot be measured.
pub fn read(f: &FnDecl, c: &Contract) -> Result<Cost, (Span, String)> {
    let ExprKind::Block(b) = &c.expr.kind else {
        unreachable!("the parser makes a block")
    };
    let growth = b.tail.as_deref().expect("the parser gives a growth");
    let shape = "`cost` is one of 1, log(n), n, n * log(n) and n * n, of one size n";
    let bad = |span: Span, m: &str| Err((span, m.to_string()));
    if !f.effects.is_empty() {
        return bad(
            c.span,
            "`cost` is measured by calling the function in a test, which has no capabilities; not yet for a function with some",
        );
    }
    // The size: a parameter of type Int, or `p.len()` of an array, a list
    // or a string.
    let param = |name: &str| f.params.iter().position(|p| p.name == name);
    let size = match b.stmts.as_slice() {
        [] => None,
        [
            Stmt::Let {
                name, value, span, ..
            },
        ] => {
            let read = match &value.kind {
                ExprKind::Var(p) => param(p).map(|i| (i, false)),
                ExprKind::Method(obj, m, args) if m == "len" && args.is_empty() => {
                    match &obj.kind {
                        ExprKind::Var(p) => param(p).map(|i| (i, true)),
                        _ => None,
                    }
                }
                _ => None,
            };
            match read {
                Some(r) => Some((name.as_str(), r, value.span)),
                None => {
                    return bad(
                        *span,
                        "a size is a parameter of type Int, or the len() of one that is an array, a list or a string",
                    );
                }
            }
        }
        [_, Stmt::Let { span, .. }, ..] => return bad(*span, "`cost` has one size, for now"),
        _ => unreachable!("the parser makes `let`s"),
    };
    let is = |e: &crate::ast::Expr, n: &str| matches!(&e.kind, ExprKind::Var(v) if v == n);
    let log = |e: &crate::ast::Expr, n: &str| matches!(&e.kind, ExprKind::Call(l, args) if l == "log" && args.len() == 1 && is(&args[0], n));
    // The size's name, as the growth uses it.
    let mut names: Vec<&str> = Vec::new();
    collect_names(growth, &mut names);
    let n = match (size, names.as_slice()) {
        (Some((n, _, _)), _) => n,
        (None, []) => "",
        (None, [n, ..]) => n,
    };
    let class = match &growth.kind {
        ExprKind::Int(1) => "GrowsConstant",
        _ if is(growth, n) => "GrowsLinear",
        _ if log(growth, n) => "GrowsLog",
        ExprKind::Binary(BinOp::Mul, a, b) if is(a, n) && is(b, n) => "GrowsQuadratic",
        ExprKind::Binary(BinOp::Mul, a, b) if is(a, n) && log(b, n) || log(a, n) && is(b, n) => {
            "GrowsNLogN"
        }
        _ => return bad(growth.span, shape),
    };
    let (param, len, at) = match size {
        Some((_, (i, len), at)) => (i, len, at),
        None if class == "GrowsConstant" => {
            // Any parameter: the work does not grow with it.
            return match f.params.iter().position(|p| sized(&p.ty).is_some()) {
                Some(i) => Ok(Cost {
                    growth: class,
                    param: i,
                    len: sized(&f.params[i].ty) == Some(true),
                }),
                None => bad(
                    c.span,
                    "`cost 1` needs a parameter of type Int, or an array, a list or a string, to grow",
                ),
            };
        }
        None => match param(n) {
            Some(i) => (i, false, growth.span),
            None => {
                return bad(
                    growth.span,
                    &format!("'{n}' is not a parameter; name the size with `where {n} = ...`"),
                );
            }
        },
    };
    match sized(&f.params[param].ty) {
        Some(l) if l == len => {}
        _ if len => return bad(at, "len() is the size of an array, a list or a string"),
        _ => return bad(at, "a size that is a parameter is an Int"),
    }
    Ok(Cost {
        growth: class,
        param,
        len,
    })
}

/// Whether a type can be a size: `Some(false)` for `Int`, `Some(true)` for
/// what has a `len()` the test can choose.
fn sized(t: &TypeExpr) -> Option<bool> {
    match t {
        TypeExpr::Named(n, args, _) => match (n.as_str(), args.len()) {
            ("Int", 0) => Some(false),
            ("String", 0) | ("Array" | "List", 1) => Some(true),
            _ => None,
        },
        _ => None,
    }
}

fn collect_names<'a>(e: &'a crate::ast::Expr, out: &mut Vec<&'a str>) {
    match &e.kind {
        ExprKind::Var(v) => out.push(v),
        ExprKind::Call(_, args) => args.iter().for_each(|a| collect_names(a, out)),
        ExprKind::Binary(_, a, b) => {
            collect_names(a, out);
            collect_names(b, out);
        }
        _ => {}
    }
}
