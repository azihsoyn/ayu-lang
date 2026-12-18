//! The checked bodies of a program's functions as text, which
//! `tests/selfhost.rs` compares with what `selfhost/typeck/body.ayu` makes.

use super::*;

/// Each function of the main package without type parameters, one a line,
/// in the order of the signatures: its locals' types and its body, or the
/// error in it. What the Ayu checker does not do yet is `(other)`.
pub fn bodies(program: &Program) -> Result<String, CompileError> {
    let mut types = Types::new();
    let g = declare(program, &mut types)?;
    let (mut sites, mut holes) = (Sites::default(), Vec::new());
    let mut decided = Decided::new();
    let mut out = String::new();
    for (i, sig) in g.sigs.iter().enumerate() {
        let d = sig.decl;
        if !d.generics.is_empty() || d.prelude || !d.package.is_empty() {
            continue;
        }
        out += &format!("fn {i}@{}:{} ", d.span.line, d.span.col);
        let checker = FnChecker::new(
            &g,
            &mut types,
            &mut sites,
            &mut holes,
            &mut decided,
            i,
            Vec::new(),
            true,
        );
        match checker.check() {
            Ok((f, _, calls)) => {
                let locals: Vec<String> = f
                    .params
                    .iter()
                    .chain(&f.locals)
                    .map(|t| show(&types, &g.adts, &[], *t))
                    .collect();
                out += &format!("[{}] ", locals.join(", "));
                dump(&types, &g.adts, &calls, &f.body, &mut out);
            }
            Err(e) => {
                out += &format!("error {}:{}: {}", e.span.line, e.span.col, e.message);
            }
        }
        out += "\n";
    }
    Ok(out)
}

/// `(kind@line:col:Type parts...)`.
fn dump(types: &Types, adts: &[AdtDef], calls: &[Instance], e: &TExpr, out: &mut String) {
    let mut children: Vec<Option<&TExpr>> = Vec::new();
    let head = match &e.kind {
        TExprKind::Int(n) => ("int", format!(" {n}")),
        TExprKind::Char(c) => ("char", format!(" {c}")),
        TExprKind::Bool(b) => ("bool", format!(" {b}")),
        TExprKind::Unit => ("unit", String::new()),
        TExprKind::Str(s) => {
            let s = s.replace('\\', "\\\\").replace('\n', "\\n");
            ("str", format!(" {}", s.replace('\r', "\\r")))
        }
        TExprKind::Local(i) => ("local", format!(" {i}")),
        TExprKind::SetLocal(i, x) => {
            children.push(Some(x));
            ("set", format!(" {i}"))
        }
        TExprKind::Call(Callee::Pending(slot), xs) => {
            children.extend(xs.iter().map(Some));
            ("call", format!(" {}", calls[*slot].0))
        }
        TExprKind::Alloc {
            tmp,
            tag: None,
            fields,
        } => {
            children.extend(fields.iter().map(Some));
            ("new", format!(" {tmp}"))
        }
        TExprKind::Alloc {
            tmp,
            tag: Some(tag),
            fields,
        } => {
            children.extend(fields.iter().map(Some));
            ("ctor", format!(" {tag} {tmp}"))
        }
        TExprKind::Load { obj, offset, .. } => {
            children.push(Some(obj));
            ("field", format!(" {}", offset / SLOT))
        }
        TExprKind::Unary(op, x) => {
            children.push(Some(x));
            let op = match op {
                UnOp::Neg => "-",
                UnOp::Not => "!",
            };
            ("unary", format!(" {op}"))
        }
        TExprKind::Binary(op, l, r) => {
            children.extend([Some(&**l), Some(&**r)]);
            ("binary", format!(" {}", op.symbol()))
        }
        TExprKind::Block(stmts, _) => {
            children.extend(stmts.iter().map(Some));
            ("block", String::new())
        }
        TExprKind::If(c, t, f) => {
            children.extend([Some(&**c), Some(&**t), f.as_deref()]);
            ("if", String::new())
        }
        TExprKind::While(c, b) => {
            children.extend([Some(&**c), Some(&**b)]);
            ("while", String::new())
        }
        TExprKind::Return(x) => {
            children.push(x.as_deref());
            ("return", String::new())
        }
        TExprKind::Break => ("break", String::new()),
        TExprKind::Continue => ("continue", String::new()),
        _ => {
            *out += "(other)";
            return;
        }
    };
    let ty = show(types, adts, &[], e.ty);
    let (line, col) = (e.span.line, e.span.col);
    *out += &format!("({}@{line}:{col}:{ty}{}", head.0, head.1);
    let child = |c: Option<&TExpr>, out: &mut String| {
        *out += " ";
        match c {
            Some(c) => dump(types, adts, calls, c, out),
            None => *out += "-",
        }
    };
    for c in children {
        child(c, out);
    }
    if let TExprKind::Block(_, tail) = &e.kind {
        *out += " =>";
        child(tail.as_deref(), out);
    }
    *out += ")";
}
