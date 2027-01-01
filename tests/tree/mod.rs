//! A program's syntax tree as text, one item a line, in the format of
//! `selfhost/parser/dump.ayu`: what the parsers and the rewrites of the two
//! compilers are compared by.
use ayu::ast::*;
use ayu::error::Span;

/// A string token's text on one line, as `selfhost/lexer` writes it.
pub fn escape(s: &str) -> String {
    let mut out = String::new();
    for c in s.chars() {
        match c {
            '\\' => out += "\\\\",
            '\n' => out += "\\n",
            '\t' => out += "\\t",
            '\r' => out += "\\r",
            '\0' => out += "\\0",
            c => out.push(c),
        }
    }
    out
}

/// The program, one item a line.
pub fn dump_program(program: &Program) -> String {
    let mut out = String::new();
    for (name, s) in &program.experimental {
        out += &format!("(experimental{} {name})\n", at(*s));
    }
    for i in &program.imports {
        out += &format!("(import{} {} {})\n", at(i.span), text(&i.path), i.alias);
    }
    for item in &program.items {
        out += &dump_item(item);
        out += "\n";
    }
    out
}

fn dump_item(item: &Item) -> String {
    match item {
        Item::Fn(f) => dump_fn(f),
        Item::Struct(d) => {
            let fields = list(&d.fields, |f| {
                format!(
                    "({}{} {} {})",
                    f.name,
                    at(f.span),
                    dump_ty(&f.ty),
                    list(&f.attrs, dump_attr)
                )
            });
            let derivation = opt(d.derivation.as_ref(), |x| {
                let parts = list(&x.parts, |p| {
                    let rule = match &p.selection {
                        Selection::All => "all".to_string(),
                        Selection::Omit(names) => format!("(omit {})", list(names, name)),
                        Selection::Pick(names) => format!(
                            "(pick {})",
                            list(names, |n| format!(
                                "({} {})",
                                name(&(n.name.clone(), n.span)),
                                opt(n.rename.as_ref(), name)
                            ))
                        ),
                    };
                    format!("({} {rule})", dump_ty(&p.source))
                });
                format!("(from {parts} {})", x.partial)
            });
            format!(
                "(struct{} {} {} {} {} {} {fields} {} {} {derivation})",
                at(d.span),
                d.name,
                d.public,
                list(&d.generics, String::clone),
                list(&d.effect_params, String::clone),
                list(&d.derives, name),
                list(&d.invariants, dump_contract),
                list(&d.attrs, dump_attr)
            )
        }
        Item::Enum(d) => {
            let variants = list(&d.variants, |v| {
                let fields = list(&v.fields, |(n, t)| {
                    format!("({} {})", opt(n.as_ref(), String::clone), dump_ty(t))
                });
                format!(
                    "({}{} {fields} {})",
                    v.name,
                    at(v.span),
                    list(&v.attrs, dump_attr)
                )
            });
            format!(
                "(enum{} {} {} {} {} {variants} {})",
                at(d.span),
                d.name,
                d.public,
                list(&d.generics, String::clone),
                list(&d.derives, name),
                list(&d.attrs, dump_attr)
            )
        }
        Item::Trait(d) => format!(
            "(trait{} {} {} {} {})",
            at(d.span),
            d.name,
            d.public,
            list(&d.generics, String::clone),
            list(&d.methods, dump_fn)
        ),
        Item::Capability(d) => format!("(capability{} {} {})", at(d.span), d.name, d.public),
        Item::Impl(d) => format!(
            "(impl{} {} {} {} {} {})",
            at(d.span),
            list(&d.generics, String::clone),
            list(&d.effect_params, String::clone),
            list(&d.bounds, |b| list(b, trait_ref)),
            opt(d.trait_ref.as_ref(), trait_ref),
            dump_ty(&d.self_ty)
        ),
    }
}

fn dump_attr(a: &Attribute) -> String {
    let args = list(&a.args, |x| {
        let value = opt(x.value.as_ref(), |v| match v {
            AttrValue::Str(s) => format!("(str {})", text(s)),
            AttrValue::Int(n) => format!("(int {n})"),
            // As for a float expression: the Ayu parser keeps the text.
            AttrValue::Float(_) => "(float)".to_string(),
            AttrValue::Bool(b) => format!("(bool {b})"),
            AttrValue::Type(t) => format!("(type {t})"),
        });
        format!("({}{} {value})", x.name, at(x.span))
    });
    format!("(@{}{} {args})", a.name, at(a.span))
}

fn dump_owner(o: &Owner) -> String {
    format!(
        "(owner{} {} {} {} {} {} {})",
        at(o.impl_span),
        dump_ty(&o.self_ty),
        opt(o.trait_name.as_ref(), name),
        o.method,
        o.has_self,
        o.required,
        o.public
    )
}

fn at(s: Span) -> String {
    format!("@{}:{}", s.line, s.col)
}

fn text(s: &str) -> String {
    format!("\"{}\"", escape(s))
}

fn list<T>(xs: &[T], f: impl Fn(&T) -> String) -> String {
    format!("[{}]", xs.iter().map(f).collect::<Vec<_>>().join(" "))
}

fn opt<T>(x: Option<&T>, f: impl Fn(&T) -> String) -> String {
    x.map_or("_".to_string(), f)
}

fn name((n, s): &(String, Span)) -> String {
    format!("{n}{}", at(*s))
}

fn trait_ref(t: &TraitRef) -> String {
    format!("{}{}{}", t.name, at(t.span), list(&t.args, dump_ty))
}

fn dump_fn(f: &FnDecl) -> String {
    let bounds = list(&f.bounds, |b| list(b, trait_ref));
    let params = list(&f.params, |p| {
        let labelled = if p.labelled { " labelled" } else { "" };
        let given = if p.given { " given" } else { "" };
        format!(
            "({}{} {}{labelled}{given})",
            p.name,
            at(p.span),
            dump_ty(&p.ty)
        )
    });
    format!(
        "(fn{} {} {} {} {} {} {} {} {} {} {} {} {} {} {})",
        at(f.span),
        f.name,
        opt(f.owner.as_ref(), dump_owner),
        f.public,
        list(&f.generics, String::clone),
        bounds,
        list(&f.effect_params, String::clone),
        params,
        opt(f.ret.as_ref(), dump_ty),
        list(&f.effects, name),
        list(&f.contracts, dump_contract),
        opt(f.test.as_ref(), |t| text(t)),
        list(&f.cases, dump_case),
        list(&f.attrs, dump_attr),
        dump_expr(&f.body),
    )
}

fn dump_param(p: &Param) -> String {
    let labelled = if p.labelled { " labelled" } else { "" };
    let given = if p.given { " given" } else { "" };
    format!(
        "({}{} {}{labelled}{given})",
        p.name,
        at(p.span),
        dump_ty(&p.ty)
    )
}

fn dump_case(c: &CaseDecl) -> String {
    format!(
        "(case{} {} {} {} {})",
        at(c.span),
        text(&c.name),
        opt(c.param.as_ref(), dump_param),
        list(&c.inputs, dump_param),
        dump_block(&c.body),
    )
}

fn dump_contract(c: &Contract) -> String {
    let kind = match c.kind {
        ContractKind::Requires => "requires",
        ContractKind::Ensures => "ensures",
        ContractKind::Invariant => "invariant",
        ContractKind::Decreases => "decreases",
        ContractKind::Same => "same",
        ContractKind::Cost => "cost",
    };
    format!(
        "({kind}{} {} {} {})",
        at(c.span),
        text(&c.text),
        dump_expr(&c.expr),
        opt(c.visible_params.as_ref(), |n| n.to_string())
    )
}

fn dump_ty(t: &TypeExpr) -> String {
    match t {
        TypeExpr::Named(n, args, s) => format!("(named{} {n} {})", at(*s), list(args, dump_ty)),
        TypeExpr::Unit(s) => format!("(unit{})", at(*s)),
        TypeExpr::Fn {
            params,
            ret,
            effects,
            span,
        } => format!(
            "(fnty{} {} {} {})",
            at(*span),
            list(params, dump_ty),
            opt(ret.as_deref(), dump_ty),
            list(effects, name)
        ),
    }
}

fn dump_pattern(p: &Pattern) -> String {
    let a = at(p.span);
    match &p.kind {
        PatternKind::Wild => format!("(wild{a})"),
        PatternKind::Bind(x) => format!("(bind{a} {x})"),
        PatternKind::Int(n) => format!("(int{a} {n})"),
        PatternKind::Char(c) => format!("(char{a} {c})"),
        PatternKind::Bool(b) => format!("(bool{a} {b})"),
        PatternKind::Str(s) => format!("(str{a} {})", text(s)),
        PatternKind::Ctor(n, subs) => format!("(ctor{a} {n} {})", list(subs, dump_pattern)),
        PatternKind::Labelled(l, x) => format!("(label{a} {l} {})", dump_pattern(x)),
        PatternKind::Struct(n, fields) => {
            let shown = list(fields, |(f, p, s)| {
                format!("({f}{} {})", at(*s), dump_pattern(p))
            });
            format!("(struct{a} {n} {shown})")
        }
        PatternKind::Seq(seq) => {
            let (front, rest, back) = (&seq.front, &seq.rest, &seq.back);
            let part = match rest {
                None => "_".to_string(),
                Some(None) => "..".to_string(),
                Some(Some(n)) => format!("..{n}"),
            };
            format!(
                "(seq{a} {} {part} {})",
                list(front, dump_pattern),
                list(back, dump_pattern)
            )
        }
    }
}

fn dump_block(b: &Block) -> String {
    format!(
        "(block{} {} {})",
        at(b.span),
        list(&b.stmts, dump_stmt),
        opt(b.tail.as_deref(), dump_expr)
    )
}

fn dump_stmt(s: &Stmt) -> String {
    match s {
        Stmt::Let {
            name,
            mutable,
            ty,
            value,
            span,
        } => format!(
            "(let{} {name} {mutable} {} {})",
            at(*span),
            opt(ty.as_ref(), dump_ty),
            dump_expr(value)
        ),
        Stmt::Expr(e) => dump_expr(e),
    }
}

fn dump_exprs(es: &[Expr]) -> String {
    list(es, dump_expr)
}

fn dump_expr(e: &Expr) -> String {
    let a = at(e.span);
    match &e.kind {
        ExprKind::Int(n) => format!("(int{a} {n})"),
        ExprKind::Float(_) => format!("(float{a})"),
        ExprKind::Char(c) => format!("(char{a} {c})"),
        ExprKind::Bool(b) => format!("(bool{a} {b})"),
        ExprKind::Unit => format!("(unit{a})"),
        ExprKind::Var(x) => format!("(var{a} {x})"),
        ExprKind::Ctor(n, args) => format!("(ctor{a} {n} {})", dump_exprs(args)),
        ExprKind::List(items) => format!("(list{a} {})", dump_exprs(items)),
        ExprKind::StructLit(n, fields) => {
            let shown = list(fields, |(f, v, s)| {
                format!("({f}{} {})", at(*s), dump_expr(v))
            });
            format!("(struct{a} {n} {shown})")
        }
        ExprKind::Field(obj, f) => format!("(field{a} {} {f})", dump_expr(obj)),
        ExprKind::Call(f, args) => format!("(call{a} {f} {})", dump_exprs(args)),
        ExprKind::Lambda {
            params,
            ret,
            effects,
            body,
        } => {
            let shown = list(params, |(p, t, s)| {
                format!("({p}{} {})", at(*s), opt(t.as_ref(), dump_ty))
            });
            format!(
                "(lambda{a} {shown} {} {} {})",
                opt(ret.as_ref(), dump_ty),
                list(effects, name),
                dump_expr(body)
            )
        }
        ExprKind::Apply(f, args) => format!("(apply{a} {} {})", dump_expr(f), dump_exprs(args)),
        ExprKind::Unary(op, x) => {
            let op = match op {
                UnOp::Neg => "-",
                UnOp::Not => "!",
            };
            format!("({op}{a} {})", dump_expr(x))
        }
        ExprKind::Binary(op, l, r) => {
            format!("({}{a} {} {})", op.symbol(), dump_expr(l), dump_expr(r))
        }
        ExprKind::Block(b) => dump_block(b),
        ExprKind::If(cond, then, els) => format!(
            "(if{a} {} {} {})",
            dump_expr(cond),
            dump_block(then),
            opt(els.as_deref(), dump_expr)
        ),
        ExprKind::Match(x, arms) => {
            let shown = list(arms, |arm| {
                format!(
                    "(arm{} {} {} {})",
                    at(arm.span),
                    dump_pattern(&arm.pat),
                    opt(arm.guard.as_ref(), dump_expr),
                    dump_expr(&arm.body)
                )
            });
            format!("(match{a} {} {shown})", dump_expr(x))
        }
        ExprKind::While(cond, contracts, body) => format!(
            "(while{a} {} {} {})",
            dump_expr(cond),
            list(contracts, dump_contract),
            dump_block(body)
        ),
        ExprKind::For(p, iter, body) => format!(
            "(for{a} {} {} {})",
            dump_pattern(p),
            dump_expr(iter),
            dump_block(body)
        ),
        ExprKind::Return(x) => format!("(return{a} {})", opt(x.as_deref(), dump_expr)),
        ExprKind::RunCase(x) => format!("(run_case{a} {})", opt(x.as_deref(), dump_expr)),
        // Made after parsing, by `lower_cases`.
        ExprKind::CaseRun { .. } | ExprKind::CaseValue(_) => unreachable!("not parsed"),
        ExprKind::Break => format!("(break{a})"),
        ExprKind::Continue => format!("(continue{a})"),
        ExprKind::Assign(x, value) => format!("(assign{a} {x} {})", dump_expr(value)),
        ExprKind::Hole(x) => format!("(hole{a} {x})"),
        ExprKind::Try(x) => format!("(try{a} {})", dump_expr(x)),
        ExprKind::Select {
            arms,
            default,
            cancelled,
        } => {
            let shown = list(arms, |arm| {
                format!(
                    "(arm{} {} {} {} {})",
                    at(arm.span),
                    opt(arm.bind.as_ref(), String::clone),
                    arm.closed,
                    dump_expr(&arm.chan),
                    dump_expr(&arm.body)
                )
            });
            format!(
                "(select{a} {shown} {} {})",
                opt(default.as_deref(), dump_expr),
                opt(cancelled.as_deref(), dump_expr)
            )
        }
        ExprKind::Str(s) => format!("(str{a} {})", text(s)),
        ExprKind::Template(parts) => format!("(template{a} {})", dump_exprs(parts)),
        ExprKind::TemplateLit(pieces, holes) => format!(
            "(tstring{a} {} {})",
            list(pieces, |p| text(p)),
            dump_exprs(holes)
        ),
        ExprKind::Method(obj, m, args) => {
            format!("(method{a} {} {m} {})", dump_expr(obj), dump_exprs(args))
        }
        ExprKind::Measure(body) => format!("(measure{a} {})", dump_expr(body)),
        ExprKind::School(body, deadline) => format!(
            "(school{a} {} {})",
            dump_expr(body),
            opt(deadline.as_deref(), dump_expr)
        ),
        ExprKind::Spawn(f, args) => format!("(spawn{a} {f} {})", dump_exprs(args)),
        ExprKind::Labelled(l, x) => format!("(label{a} {l} {})", dump_expr(x)),
    }
}
