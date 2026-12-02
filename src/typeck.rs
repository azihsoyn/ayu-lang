//! Type checking and name resolution.
//!
//! Turns the AST into a typed IR in which every expression carries its type,
//! every variable is a Wasm local index and every field access is an offset.

use crate::ast::*;
use crate::error::{CompileError, Span};
use std::collections::HashMap;

// ----------------------------------------------------------------- types

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Type {
    Int,
    Bool,
    Unit,
    /// The type of expressions that never produce a value (`return`, ...).
    Never,
    /// A user-defined struct or enum, by index into [`TProgram::adts`].
    Adt(usize),
}

#[derive(Debug)]
pub struct AdtDef {
    pub name: String,
    pub kind: AdtKind,
}

#[derive(Debug)]
pub enum AdtKind {
    Struct { fields: Vec<(String, Type)> },
    Enum { variants: Vec<VariantDef> },
}

#[derive(Debug)]
pub struct VariantDef {
    pub name: String,
    pub fields: Vec<Type>,
}

/// Heap layout. Every field occupies an 8-byte slot. Enum objects start
/// with an 8-byte header holding the variant tag.
pub const ENUM_HEADER: u32 = 8;
pub const SLOT: u32 = 8;

// ------------------------------------------------------------- typed IR

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Builtin {
    Print,
}

impl Builtin {
    pub const ALL: [Builtin; 1] = [Builtin::Print];

    pub fn name(self) -> &'static str {
        match self {
            Builtin::Print => "print",
        }
    }

    pub fn params(self) -> &'static [Type] {
        match self {
            Builtin::Print => &[Type::Int],
        }
    }

    pub fn ret(self) -> Type {
        match self {
            Builtin::Print => Type::Unit,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Callee {
    User(usize),
    Builtin(Builtin),
}

#[derive(Debug)]
pub struct TProgram {
    pub adts: Vec<AdtDef>,
    pub funcs: Vec<TFunc>,
}

#[derive(Debug)]
pub struct TFunc {
    pub name: String,
    pub public: bool,
    pub params: Vec<Type>,
    pub ret: Type,
    /// Locals beyond the parameters, in index order.
    pub locals: Vec<Type>,
    pub body: TExpr,
}

#[derive(Debug)]
pub struct TExpr {
    pub kind: TExprKind,
    pub ty: Type,
}

#[derive(Debug)]
pub enum TExprKind {
    Int(i64),
    Bool(bool),
    Unit,
    Local(u32),
    SetLocal(u32, Box<TExpr>),
    Call(Callee, Vec<TExpr>),
    Unary(UnOp, Box<TExpr>),
    Binary(BinOp, Box<TExpr>, Box<TExpr>),
    /// Allocates an object, writes `tag` (enums only) and the fields, and yields the pointer.
    Alloc {
        tmp: u32,
        tag: Option<i32>,
        fields: Vec<TExpr>,
    },
    /// Loads the field at byte `offset` of the object `obj` points to.
    Load {
        obj: Box<TExpr>,
        offset: u32,
    },
    Block(Vec<TExpr>, Option<Box<TExpr>>),
    If(Box<TExpr>, Box<TExpr>, Option<Box<TExpr>>),
    While(Box<TExpr>, Box<TExpr>),
    Match {
        scrut: Box<TExpr>,
        local: u32,
        arms: Vec<TArm>,
    },
    Return(Option<Box<TExpr>>),
}

#[derive(Debug)]
pub struct TArm {
    pub pat: TPat,
    pub guard: Option<TExpr>,
    pub body: TExpr,
}

#[derive(Debug)]
pub enum TPat {
    Wild,
    Bind(u32),
    Int(i64),
    Bool(bool),
    /// An enum variant. Each field pattern comes with its type.
    Ctor {
        tag: i32,
        fields: Vec<(TPat, Type)>,
    },
}

impl TPat {
    pub fn is_irrefutable(&self) -> bool {
        matches!(self, TPat::Wild | TPat::Bind(_))
    }
}

// ------------------------------------------------------------- checking

struct Globals {
    adts: Vec<AdtDef>,
    types: HashMap<String, usize>,
    /// Constructor name -> (enum index, variant index).
    ctors: HashMap<String, (usize, usize)>,
    /// Function name -> (index, parameter types, return type).
    fns: HashMap<String, (usize, Vec<Type>, Type)>,
}

impl Globals {
    fn type_name(&self, ty: Type) -> String {
        match ty {
            Type::Int => "Int".into(),
            Type::Bool => "Bool".into(),
            Type::Unit => "()".into(),
            Type::Never => "Never".into(),
            Type::Adt(i) => self.adts[i].name.clone(),
        }
    }

    fn resolve(&self, t: &TypeExpr) -> Result<Type, CompileError> {
        match t {
            TypeExpr::Unit(_) => Ok(Type::Unit),
            TypeExpr::Named(name, span) => match name.as_str() {
                "Int" => Ok(Type::Int),
                "Bool" => Ok(Type::Bool),
                _ => self
                    .types
                    .get(name)
                    .map(|i| Type::Adt(*i))
                    .ok_or_else(|| CompileError::new(*span, format!("unknown type '{name}'"))),
            },
        }
    }

    fn field_type(&self, t: &TypeExpr) -> Result<Type, CompileError> {
        let ty = self.resolve(t)?;
        if ty == Type::Unit {
            return Err(CompileError::new(
                t.span(),
                "fields of type () are not allowed",
            ));
        }
        Ok(ty)
    }
}

pub fn check(program: &Program) -> Result<TProgram, CompileError> {
    let mut g = Globals {
        adts: Vec::new(),
        types: HashMap::new(),
        ctors: HashMap::new(),
        fns: HashMap::new(),
    };

    // Pass 1: declare type names so that types can refer to each other.
    for item in &program.items {
        let (name, span, kind) = match item {
            Item::Struct(s) => (&s.name, s.span, AdtKind::Struct { fields: Vec::new() }),
            Item::Enum(e) => (
                &e.name,
                e.span,
                AdtKind::Enum {
                    variants: Vec::new(),
                },
            ),
            Item::Fn(_) => continue,
        };
        if matches!(name.as_str(), "Int" | "Bool") || g.types.contains_key(name) {
            return Err(CompileError::new(
                span,
                format!("type '{name}' is defined twice"),
            ));
        }
        g.types.insert(name.clone(), g.adts.len());
        g.adts.push(AdtDef {
            name: name.clone(),
            kind,
        });
    }

    // Pass 2: fill in fields and variants, and collect function signatures.
    let mut fn_decls = Vec::new();
    for item in &program.items {
        match item {
            Item::Struct(s) => {
                let mut fields: Vec<(String, Type)> = Vec::new();
                for f in &s.fields {
                    if fields.iter().any(|(n, _)| n == &f.name) {
                        return Err(CompileError::new(
                            f.span,
                            format!("duplicate field '{}'", f.name),
                        ));
                    }
                    fields.push((f.name.clone(), g.field_type(&f.ty)?));
                }
                let idx = g.types[&s.name];
                g.adts[idx].kind = AdtKind::Struct { fields };
            }
            Item::Enum(e) => {
                let idx = g.types[&e.name];
                let mut variants = Vec::new();
                for (vi, v) in e.variants.iter().enumerate() {
                    if g.ctors.insert(v.name.clone(), (idx, vi)).is_some() {
                        return Err(CompileError::new(
                            v.span,
                            format!("constructor '{}' is defined twice", v.name),
                        ));
                    }
                    let fields = v
                        .fields
                        .iter()
                        .map(|(_, t)| g.field_type(t))
                        .collect::<Result<_, _>>()?;
                    variants.push(VariantDef {
                        name: v.name.clone(),
                        fields,
                    });
                }
                if variants.is_empty() {
                    return Err(CompileError::new(
                        e.span,
                        format!("enum '{}' has no variants", e.name),
                    ));
                }
                g.adts[idx].kind = AdtKind::Enum { variants };
            }
            Item::Fn(f) => {
                if Builtin::ALL.iter().any(|b| b.name() == f.name) {
                    return Err(CompileError::new(
                        f.span,
                        format!("'{}' is a builtin function", f.name),
                    ));
                }
                let params = f
                    .params
                    .iter()
                    .map(|p| g.resolve(&p.ty))
                    .collect::<Result<Vec<_>, _>>()?;
                let ret = match &f.ret {
                    Some(t) => g.resolve(t)?,
                    None => Type::Unit,
                };
                if g.fns
                    .insert(f.name.clone(), (fn_decls.len(), params, ret))
                    .is_some()
                {
                    return Err(CompileError::new(
                        f.span,
                        format!("function '{}' is defined twice", f.name),
                    ));
                }
                fn_decls.push(f);
            }
        }
    }

    let funcs = fn_decls
        .iter()
        .map(|f| FnChecker::new(&g, f).check())
        .collect::<Result<_, _>>()?;
    Ok(TProgram {
        adts: g.adts,
        funcs,
    })
}

struct LocalVar {
    index: u32,
    ty: Type,
    mutable: bool,
}

struct FnChecker<'a> {
    g: &'a Globals,
    decl: &'a FnDecl,
    ret: Type,
    scopes: Vec<HashMap<String, LocalVar>>,
    local_types: Vec<Type>,
}

impl<'a> FnChecker<'a> {
    fn new(g: &'a Globals, decl: &'a FnDecl) -> Self {
        let ret = g.fns[&decl.name].2;
        Self {
            g,
            decl,
            ret,
            scopes: vec![HashMap::new()],
            local_types: Vec::new(),
        }
    }

    fn err<T>(&self, span: Span, msg: impl Into<String>) -> Result<T, CompileError> {
        Err(CompileError::new(span, msg))
    }

    fn name(&self, ty: Type) -> String {
        self.g.type_name(ty)
    }

    fn check(mut self) -> Result<TFunc, CompileError> {
        let params = self.g.fns[&self.decl.name].1.clone();
        for (p, ty) in self.decl.params.iter().zip(&params) {
            if self.scopes[0].contains_key(&p.name) {
                return self.err(p.span, format!("duplicate parameter '{}'", p.name));
            }
            if *ty == Type::Unit {
                return self.err(p.span, "parameters of type () are not allowed");
            }
            self.declare(&p.name, *ty, false);
        }
        let body = self.expr(&self.decl.body)?;
        self.expect(self.ret, &body, self.decl.body.span)?;
        let n_params = params.len();
        Ok(TFunc {
            name: self.decl.name.clone(),
            public: self.decl.public,
            params,
            ret: self.ret,
            locals: self.local_types[n_params..].to_vec(),
            body,
        })
    }

    fn new_local(&mut self, ty: Type) -> u32 {
        self.local_types.push(ty);
        (self.local_types.len() - 1) as u32
    }

    fn declare(&mut self, name: &str, ty: Type, mutable: bool) -> u32 {
        let index = self.new_local(ty);
        self.scopes
            .last_mut()
            .unwrap()
            .insert(name.to_string(), LocalVar { index, ty, mutable });
        index
    }

    fn lookup(&self, name: &str, span: Span) -> Result<&LocalVar, CompileError> {
        self.scopes
            .iter()
            .rev()
            .find_map(|s| s.get(name))
            .ok_or_else(|| CompileError::new(span, format!("unknown variable '{name}'")))
    }

    /// Checks that `expr` has type `expected`. `Never` is compatible with every type.
    fn expect(&self, expected: Type, expr: &TExpr, span: Span) -> Result<(), CompileError> {
        if expr.ty == expected || expr.ty == Type::Never {
            Ok(())
        } else {
            self.err(
                span,
                format!(
                    "type mismatch: expected {}, found {}",
                    self.name(expected),
                    self.name(expr.ty)
                ),
            )
        }
    }

    /// The common type of two branches, where `Never` defers to the other side.
    fn join(&self, a: Type, b: Type, span: Span) -> Result<Type, CompileError> {
        match (a, b) {
            (Type::Never, t) | (t, Type::Never) => Ok(t),
            (a, b) if a == b => Ok(a),
            (a, b) => self.err(
                span,
                format!(
                    "branches have different types: {} and {}",
                    self.name(a),
                    self.name(b)
                ),
            ),
        }
    }

    fn block(&mut self, b: &Block) -> Result<TExpr, CompileError> {
        self.scopes.push(HashMap::new());
        let result = self.block_inner(b);
        self.scopes.pop();
        result
    }

    fn block_inner(&mut self, b: &Block) -> Result<TExpr, CompileError> {
        let mut stmts = Vec::new();
        let mut diverges = false;
        for s in &b.stmts {
            let t = match s {
                Stmt::Let {
                    name,
                    mutable,
                    ty,
                    value,
                    span,
                } => {
                    let value = self.expr(value)?;
                    let ty = match ty {
                        Some(t) => {
                            let t = self.g.resolve(t)?;
                            self.expect(t, &value, *span)?;
                            t
                        }
                        None => value.ty,
                    };
                    if matches!(ty, Type::Unit | Type::Never) {
                        return self.err(
                            *span,
                            format!("cannot bind a value of type {}", self.name(ty)),
                        );
                    }
                    // Declared after the initializer, so `let x = x + 1` refers to the outer x.
                    let idx = self.declare(name, ty, *mutable);
                    TExpr {
                        kind: TExprKind::SetLocal(idx, Box::new(value)),
                        ty: Type::Unit,
                    }
                }
                Stmt::Expr(e) => self.expr(e)?,
            };
            diverges |= t.ty == Type::Never;
            stmts.push(t);
        }
        let tail = match &b.tail {
            Some(e) => Some(Box::new(self.expr(e)?)),
            None => None,
        };
        let ty = match &tail {
            _ if diverges => Type::Never,
            Some(t) => t.ty,
            None => Type::Unit,
        };
        Ok(TExpr {
            kind: TExprKind::Block(stmts, tail),
            ty,
        })
    }

    fn expr(&mut self, e: &Expr) -> Result<TExpr, CompileError> {
        let span = e.span;
        let (kind, ty) = match &e.kind {
            ExprKind::Int(n) => (TExprKind::Int(*n), Type::Int),
            ExprKind::Bool(b) => (TExprKind::Bool(*b), Type::Bool),
            ExprKind::Unit => (TExprKind::Unit, Type::Unit),
            ExprKind::Var(name) => {
                let v = self.lookup(name, span)?;
                (TExprKind::Local(v.index), v.ty)
            }
            ExprKind::Assign(name, value) => {
                let value = self.expr(value)?;
                let v = self.lookup(name, span)?;
                if !v.mutable {
                    return self.err(
                        span,
                        format!("cannot assign to '{name}' because it was declared with `let`; use `var` to make it mutable"),
                    );
                }
                let (index, ty) = (v.index, v.ty);
                self.expect(ty, &value, span)?;
                (TExprKind::SetLocal(index, Box::new(value)), Type::Unit)
            }
            ExprKind::Unary(op, operand) => {
                let operand = self.expr(operand)?;
                let ty = match op {
                    UnOp::Neg => Type::Int,
                    UnOp::Not => Type::Bool,
                };
                self.expect(ty, &operand, span)?;
                (TExprKind::Unary(*op, Box::new(operand)), ty)
            }
            ExprKind::Binary(op, lhs, rhs) => {
                let lhs = self.expr(lhs)?;
                let rhs = self.expr(rhs)?;
                let ty = match op {
                    BinOp::Add | BinOp::Sub | BinOp::Mul | BinOp::Div | BinOp::Rem => {
                        self.expect(Type::Int, &lhs, span)?;
                        self.expect(Type::Int, &rhs, span)?;
                        Type::Int
                    }
                    BinOp::Lt | BinOp::Le | BinOp::Gt | BinOp::Ge => {
                        self.expect(Type::Int, &lhs, span)?;
                        self.expect(Type::Int, &rhs, span)?;
                        Type::Bool
                    }
                    BinOp::Eq | BinOp::Ne => {
                        if !matches!(lhs.ty, Type::Int | Type::Bool) {
                            return self.err(
                                span,
                                format!(
                                    "`==` and `!=` are not supported for type {} yet",
                                    self.name(lhs.ty)
                                ),
                            );
                        }
                        self.expect(lhs.ty, &rhs, span)?;
                        Type::Bool
                    }
                    BinOp::And | BinOp::Or => {
                        self.expect(Type::Bool, &lhs, span)?;
                        self.expect(Type::Bool, &rhs, span)?;
                        Type::Bool
                    }
                };
                (TExprKind::Binary(*op, Box::new(lhs), Box::new(rhs)), ty)
            }
            ExprKind::Call(name, args) => {
                let (callee, params, ret) = if let Some((idx, params, ret)) = self.g.fns.get(name) {
                    (Callee::User(*idx), params.clone(), *ret)
                } else if let Some(b) = Builtin::ALL.iter().find(|b| b.name() == name) {
                    (Callee::Builtin(*b), b.params().to_vec(), b.ret())
                } else {
                    return self.err(span, format!("unknown function '{name}'"));
                };
                let args = self.args(name, &params, args, span)?;
                (TExprKind::Call(callee, args), ret)
            }
            ExprKind::Ctor(name, args) => {
                let Some(&(adt, vi)) = self.g.ctors.get(name) else {
                    if self.g.types.contains_key(name) {
                        return self.err(span, format!("'{name}' is a struct; create it with `{name} {{ field: value, ... }}`"));
                    }
                    return self.err(span, format!("unknown constructor '{name}'"));
                };
                let AdtKind::Enum { variants } = &self.g.adts[adt].kind else {
                    unreachable!()
                };
                let params = variants[vi].fields.clone();
                let fields = self.args(name, &params, args, span)?;
                let tmp = self.new_local(Type::Adt(adt));
                (
                    TExprKind::Alloc {
                        tmp,
                        tag: Some(vi as i32),
                        fields,
                    },
                    Type::Adt(adt),
                )
            }
            ExprKind::StructLit(name, inits) => {
                let adt = match self.g.types.get(name) {
                    Some(&i) if matches!(self.g.adts[i].kind, AdtKind::Struct { .. }) => i,
                    _ => return self.err(span, format!("unknown struct '{name}'")),
                };
                let AdtKind::Struct { fields } = &self.g.adts[adt].kind else {
                    unreachable!()
                };
                let mut values: Vec<Option<TExpr>> = (0..fields.len()).map(|_| None).collect();
                for (fname, value, fspan) in inits {
                    let Some(i) = fields.iter().position(|(n, _)| n == fname) else {
                        return self.err(*fspan, format!("struct '{name}' has no field '{fname}'"));
                    };
                    if values[i].is_some() {
                        return self.err(*fspan, format!("field '{fname}' is given twice"));
                    }
                    let v = self.expr(value)?;
                    self.expect(fields[i].1, &v, value.span)?;
                    values[i] = Some(v);
                }
                if let Some(i) = values.iter().position(Option::is_none) {
                    return self.err(span, format!("missing field '{}' in '{name}'", fields[i].0));
                }
                let tmp = self.new_local(Type::Adt(adt));
                let fields = values.into_iter().map(Option::unwrap).collect();
                (
                    TExprKind::Alloc {
                        tmp,
                        tag: None,
                        fields,
                    },
                    Type::Adt(adt),
                )
            }
            ExprKind::Field(obj, fname) => {
                let obj = self.expr(obj)?;
                let fields = match obj.ty {
                    Type::Adt(i) => match &self.g.adts[i].kind {
                        AdtKind::Struct { fields } => fields,
                        AdtKind::Enum { .. } => {
                            return self.err(
                                span,
                                format!(
                                    "'{}' is an enum; use `match` to read its fields",
                                    self.name(obj.ty)
                                ),
                            );
                        }
                    },
                    t => return self.err(span, format!("type {} has no fields", self.name(t))),
                };
                let Some(i) = fields.iter().position(|(n, _)| n == fname) else {
                    return self.err(
                        span,
                        format!("struct '{}' has no field '{fname}'", self.name(obj.ty)),
                    );
                };
                let ty = fields[i].1;
                (
                    TExprKind::Load {
                        obj: Box::new(obj),
                        offset: SLOT * i as u32,
                    },
                    ty,
                )
            }
            ExprKind::Block(b) => {
                let t = self.block(b)?;
                return Ok(t);
            }
            ExprKind::If(cond, then, els) => {
                let cond = self.expr(cond)?;
                self.expect(Type::Bool, &cond, span)?;
                let then = self.block(then)?;
                match els {
                    Some(els) => {
                        let els = self.expr(els)?;
                        let ty = self.join(then.ty, els.ty, span)?;
                        (
                            TExprKind::If(Box::new(cond), Box::new(then), Some(Box::new(els))),
                            ty,
                        )
                    }
                    None => {
                        if !matches!(then.ty, Type::Unit | Type::Never) {
                            return self.err(
                                span,
                                format!("`if` without `else` must have type (), but this one has type {}; add an `else` branch", self.name(then.ty)),
                            );
                        }
                        (
                            TExprKind::If(Box::new(cond), Box::new(then), None),
                            Type::Unit,
                        )
                    }
                }
            }
            ExprKind::While(cond, body) => {
                let cond = self.expr(cond)?;
                self.expect(Type::Bool, &cond, span)?;
                let body = self.block(body)?;
                (TExprKind::While(Box::new(cond), Box::new(body)), Type::Unit)
            }
            ExprKind::Return(value) => {
                let value = match value {
                    Some(v) => {
                        let tv = self.expr(v)?;
                        self.expect(self.ret, &tv, v.span)?;
                        Some(Box::new(tv))
                    }
                    None if self.ret == Type::Unit => None,
                    None => {
                        return self.err(
                            span,
                            format!("expected a return value of type {}", self.name(self.ret)),
                        );
                    }
                };
                (TExprKind::Return(value), Type::Never)
            }
            ExprKind::Match(scrut, arms) => return self.match_expr(scrut, arms, span),
        };
        Ok(TExpr { kind, ty })
    }

    fn args(
        &mut self,
        name: &str,
        params: &[Type],
        args: &[Expr],
        span: Span,
    ) -> Result<Vec<TExpr>, CompileError> {
        if params.len() != args.len() {
            return self.err(
                span,
                format!(
                    "'{name}' takes {} argument(s), but {} were given",
                    params.len(),
                    args.len()
                ),
            );
        }
        let mut out = Vec::with_capacity(args.len());
        for (arg, pty) in args.iter().zip(params) {
            let a = self.expr(arg)?;
            self.expect(*pty, &a, arg.span)?;
            out.push(a);
        }
        Ok(out)
    }

    fn match_expr(
        &mut self,
        scrut: &Expr,
        arms: &[Arm],
        span: Span,
    ) -> Result<TExpr, CompileError> {
        let scrut = self.expr(scrut)?;
        if matches!(scrut.ty, Type::Unit | Type::Never) {
            return self.err(
                span,
                format!("cannot match on a value of type {}", self.name(scrut.ty)),
            );
        }
        let local = self.new_local(scrut.ty);
        let mut tarms = Vec::new();
        let mut ty = Type::Never;
        for arm in arms {
            self.scopes.push(HashMap::new());
            let result = (|| {
                let pat = self.pattern(&arm.pat, scrut.ty)?;
                let guard = match &arm.guard {
                    Some(g) => {
                        let tg = self.expr(g)?;
                        self.expect(Type::Bool, &tg, g.span)?;
                        Some(tg)
                    }
                    None => None,
                };
                let body = self.expr(&arm.body)?;
                Ok::<_, CompileError>(TArm { pat, guard, body })
            })();
            self.scopes.pop();
            let tarm = result?;
            ty = self.join(ty, tarm.body.ty, arm.body.span)?;
            tarms.push(tarm);
        }
        self.check_exhaustive(scrut.ty, &tarms, span)?;
        Ok(TExpr {
            kind: TExprKind::Match {
                scrut: Box::new(scrut),
                local,
                arms: tarms,
            },
            ty,
        })
    }

    fn pattern(&mut self, p: &Pattern, ty: Type) -> Result<TPat, CompileError> {
        let span = p.span;
        Ok(match &p.kind {
            PatternKind::Wild => TPat::Wild,
            PatternKind::Bind(name) => {
                if self.scopes.last().unwrap().contains_key(name) {
                    return self.err(span, format!("'{name}' is bound twice in this pattern"));
                }
                TPat::Bind(self.declare(name, ty, false))
            }
            PatternKind::Int(n) => {
                if ty != Type::Int {
                    return self.err(
                        span,
                        format!(
                            "expected a pattern of type {}, found an integer",
                            self.name(ty)
                        ),
                    );
                }
                TPat::Int(*n)
            }
            PatternKind::Bool(b) => {
                if ty != Type::Bool {
                    return self.err(
                        span,
                        format!(
                            "expected a pattern of type {}, found a boolean",
                            self.name(ty)
                        ),
                    );
                }
                TPat::Bool(*b)
            }
            PatternKind::Ctor(name, subs) => {
                let Some(&(adt, vi)) = self.g.ctors.get(name) else {
                    return self.err(span, format!("unknown constructor '{name}'"));
                };
                if ty != Type::Adt(adt) {
                    return self.err(
                        span,
                        format!(
                            "constructor '{name}' belongs to {}, but the value has type {}",
                            self.g.adts[adt].name,
                            self.name(ty)
                        ),
                    );
                }
                let AdtKind::Enum { variants } = &self.g.adts[adt].kind else {
                    unreachable!()
                };
                let ftys = variants[vi].fields.clone();
                if ftys.len() != subs.len() {
                    return self.err(
                        span,
                        format!(
                            "'{name}' has {} field(s), but the pattern has {}",
                            ftys.len(),
                            subs.len()
                        ),
                    );
                }
                let mut fields = Vec::new();
                for (sub, fty) in subs.iter().zip(ftys) {
                    fields.push((self.pattern(sub, fty)?, fty));
                }
                TPat::Ctor {
                    tag: vi as i32,
                    fields,
                }
            }
        })
    }

    /// Conservative exhaustiveness check. An arm counts towards coverage only if it
    /// has no guard; a variant is covered by an arm whose field patterns are all
    /// irrefutable. Nested refutable patterns need a fallback arm.
    fn check_exhaustive(&self, ty: Type, arms: &[TArm], span: Span) -> Result<(), CompileError> {
        let unguarded = || arms.iter().filter(|a| a.guard.is_none());
        if unguarded().any(|a| a.pat.is_irrefutable()) {
            return Ok(());
        }
        let missing: Vec<String> = match ty {
            Type::Bool => [true, false]
                .into_iter()
                .filter(|b| !unguarded().any(|a| matches!(a.pat, TPat::Bool(x) if x == *b)))
                .map(|b| b.to_string())
                .collect(),
            Type::Adt(i) => match &self.g.adts[i].kind {
                AdtKind::Enum { variants } => variants
                    .iter()
                    .enumerate()
                    .filter(|(vi, _)| {
                        !unguarded().any(|a| match &a.pat {
                            TPat::Ctor { tag, fields } => {
                                *tag == *vi as i32 && fields.iter().all(|(p, _)| p.is_irrefutable())
                            }
                            _ => false,
                        })
                    })
                    .map(|(_, v)| {
                        if v.fields.is_empty() {
                            v.name.clone()
                        } else {
                            format!("{}(..)", v.name)
                        }
                    })
                    .collect(),
                AdtKind::Struct { .. } => vec!["_".into()],
            },
            _ => vec!["_".into()],
        };
        if missing.is_empty() {
            Ok(())
        } else {
            self.err(
                span,
                format!("non-exhaustive match: not covered: {}", missing.join(", ")),
            )
        }
    }
}
