//! Type checking and name resolution.
//!
//! Turns the parsed AST into a small typed IR where every expression carries
//! its type and every variable is resolved to a Wasm local index.

use crate::ast::*;
use crate::error::{CompileError, Span};
use std::collections::HashMap;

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
    pub body: Vec<TStmt>,
}

#[derive(Debug)]
pub enum TStmt {
    SetLocal(u32, TExpr),
    If(TExpr, Vec<TStmt>, Vec<TStmt>),
    While(TExpr, Vec<TStmt>),
    Return(Option<TExpr>),
    Expr(TExpr),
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
    Local(u32),
    Unary(UnOp, Box<TExpr>),
    Binary(BinOp, Box<TExpr>, Box<TExpr>),
    Call(Callee, Vec<TExpr>),
}

struct Signature {
    params: Vec<Type>,
    ret: Type,
}

pub fn check(program: &Program) -> Result<TProgram, CompileError> {
    let mut sigs: HashMap<&str, (usize, Signature)> = HashMap::new();
    for (i, f) in program.funcs.iter().enumerate() {
        if Builtin::ALL.iter().any(|b| b.name() == f.name) {
            return Err(CompileError::new(
                f.span,
                format!("'{}' is a builtin function", f.name),
            ));
        }
        let sig = Signature {
            params: f.params.iter().map(|p| p.ty).collect(),
            ret: f.ret,
        };
        if sigs.insert(&f.name, (i, sig)).is_some() {
            return Err(CompileError::new(
                f.span,
                format!("function '{}' is defined twice", f.name),
            ));
        }
    }

    let funcs = program
        .funcs
        .iter()
        .map(|f| FnChecker::new(&sigs, f).check())
        .collect::<Result<_, _>>()?;
    Ok(TProgram { funcs })
}

struct FnChecker<'a> {
    sigs: &'a HashMap<&'a str, (usize, Signature)>,
    decl: &'a FnDecl,
    /// Lexical scopes, innermost last. Maps a name to (local index, type).
    scopes: Vec<HashMap<String, (u32, Type)>>,
    local_types: Vec<Type>,
}

impl<'a> FnChecker<'a> {
    fn new(sigs: &'a HashMap<&'a str, (usize, Signature)>, decl: &'a FnDecl) -> Self {
        Self {
            sigs,
            decl,
            scopes: vec![HashMap::new()],
            local_types: Vec::new(),
        }
    }

    fn check(mut self) -> Result<TFunc, CompileError> {
        for p in &self.decl.params {
            if self.scopes[0].contains_key(&p.name) {
                return Err(CompileError::new(
                    p.span,
                    format!("duplicate parameter '{}'", p.name),
                ));
            }
            self.declare(&p.name, p.ty);
        }
        let body = self.block(&self.decl.body)?;
        if self.decl.ret != Type::Unit && !always_returns(&self.decl.body) {
            return Err(CompileError::new(
                self.decl.span,
                format!(
                    "function '{}' may finish without returning a value",
                    self.decl.name
                ),
            ));
        }
        let n_params = self.decl.params.len();
        Ok(TFunc {
            name: self.decl.name.clone(),
            public: self.decl.public,
            params: self.decl.params.iter().map(|p| p.ty).collect(),
            ret: self.decl.ret,
            locals: self.local_types[n_params..].to_vec(),
            body,
        })
    }

    fn declare(&mut self, name: &str, ty: Type) -> u32 {
        let idx = self.local_types.len() as u32;
        self.local_types.push(ty);
        self.scopes
            .last_mut()
            .unwrap()
            .insert(name.to_string(), (idx, ty));
        idx
    }

    fn lookup(&self, name: &str, span: Span) -> Result<(u32, Type), CompileError> {
        self.scopes
            .iter()
            .rev()
            .find_map(|s| s.get(name).copied())
            .ok_or_else(|| CompileError::new(span, format!("unknown variable '{name}'")))
    }

    fn block(&mut self, stmts: &[Stmt]) -> Result<Vec<TStmt>, CompileError> {
        self.scopes.push(HashMap::new());
        let out = stmts.iter().map(|s| self.stmt(s)).collect();
        self.scopes.pop();
        out
    }

    fn stmt(&mut self, stmt: &Stmt) -> Result<TStmt, CompileError> {
        Ok(match stmt {
            Stmt::Let {
                name,
                ty,
                value,
                span,
            } => {
                let value = self.expr(value)?;
                let ty = match ty {
                    Some(t) => {
                        expect_type(*t, &value, *span)?;
                        *t
                    }
                    None => value.ty,
                };
                if ty == Type::Unit {
                    return Err(CompileError::new(*span, "cannot bind a value of type ()"));
                }
                // Declare after checking the initializer so `let x = x + 1;` refers to the outer x.
                let idx = self.declare(name, ty);
                TStmt::SetLocal(idx, value)
            }
            Stmt::Assign { name, value, span } => {
                let (idx, ty) = self.lookup(name, *span)?;
                let value = self.expr(value)?;
                expect_type(ty, &value, *span)?;
                TStmt::SetLocal(idx, value)
            }
            Stmt::If {
                cond,
                then,
                els,
                span,
            } => {
                let cond = self.expr(cond)?;
                expect_type(Type::Bool, &cond, *span)?;
                let then = self.block(then)?;
                let els = match els {
                    Some(b) => self.block(b)?,
                    None => Vec::new(),
                };
                TStmt::If(cond, then, els)
            }
            Stmt::While { cond, body, span } => {
                let cond = self.expr(cond)?;
                expect_type(Type::Bool, &cond, *span)?;
                TStmt::While(cond, self.block(body)?)
            }
            Stmt::Return { value, span } => {
                let ret = self.decl.ret;
                match value {
                    Some(v) => {
                        let v = self.expr(v)?;
                        expect_type(ret, &v, *span)?;
                        TStmt::Return(Some(v))
                    }
                    None if ret == Type::Unit => TStmt::Return(None),
                    None => {
                        return Err(CompileError::new(
                            *span,
                            format!("expected a return value of type {ret}"),
                        ));
                    }
                }
            }
            Stmt::Expr(e) => TStmt::Expr(self.expr(e)?),
        })
    }

    fn expr(&mut self, expr: &Expr) -> Result<TExpr, CompileError> {
        let span = expr.span;
        let (kind, ty) = match &expr.kind {
            ExprKind::Int(n) => (TExprKind::Int(*n), Type::Int),
            ExprKind::Bool(b) => (TExprKind::Bool(*b), Type::Bool),
            ExprKind::Var(name) => {
                let (idx, ty) = self.lookup(name, span)?;
                (TExprKind::Local(idx), ty)
            }
            ExprKind::Unary(op, operand) => {
                let operand = self.expr(operand)?;
                let ty = match op {
                    UnOp::Neg => Type::Int,
                    UnOp::Not => Type::Bool,
                };
                expect_type(ty, &operand, span)?;
                (TExprKind::Unary(*op, Box::new(operand)), ty)
            }
            ExprKind::Binary(op, lhs, rhs) => {
                let lhs = self.expr(lhs)?;
                let rhs = self.expr(rhs)?;
                let ty = match op {
                    BinOp::Add | BinOp::Sub | BinOp::Mul | BinOp::Div | BinOp::Rem => {
                        expect_type(Type::Int, &lhs, span)?;
                        expect_type(Type::Int, &rhs, span)?;
                        Type::Int
                    }
                    BinOp::Lt | BinOp::Le | BinOp::Gt | BinOp::Ge => {
                        expect_type(Type::Int, &lhs, span)?;
                        expect_type(Type::Int, &rhs, span)?;
                        Type::Bool
                    }
                    BinOp::Eq | BinOp::Ne => {
                        if lhs.ty == Type::Unit {
                            return Err(CompileError::new(
                                span,
                                "cannot compare values of type ()",
                            ));
                        }
                        expect_type(lhs.ty, &rhs, span)?;
                        Type::Bool
                    }
                    BinOp::And | BinOp::Or => {
                        expect_type(Type::Bool, &lhs, span)?;
                        expect_type(Type::Bool, &rhs, span)?;
                        Type::Bool
                    }
                };
                (TExprKind::Binary(*op, Box::new(lhs), Box::new(rhs)), ty)
            }
            ExprKind::Call(name, args) => {
                let (callee, params, ret) = if let Some((idx, sig)) = self.sigs.get(name.as_str()) {
                    (Callee::User(*idx), sig.params.as_slice(), sig.ret)
                } else if let Some(b) = Builtin::ALL.iter().find(|b| b.name() == name) {
                    (Callee::Builtin(*b), b.params(), b.ret())
                } else {
                    return Err(CompileError::new(
                        span,
                        format!("unknown function '{name}'"),
                    ));
                };
                if params.len() != args.len() {
                    return Err(CompileError::new(
                        span,
                        format!(
                            "'{name}' takes {} argument(s), but {} were given",
                            params.len(),
                            args.len()
                        ),
                    ));
                }
                let params = params.to_vec();
                let mut targs = Vec::with_capacity(args.len());
                for (arg, pty) in args.iter().zip(params) {
                    let a = self.expr(arg)?;
                    expect_type(pty, &a, arg.span)?;
                    targs.push(a);
                }
                (TExprKind::Call(callee, targs), ret)
            }
        };
        Ok(TExpr { kind, ty })
    }
}

fn expect_type(expected: Type, expr: &TExpr, span: Span) -> Result<(), CompileError> {
    if expr.ty == expected {
        Ok(())
    } else {
        Err(CompileError::new(
            span,
            format!("type mismatch: expected {expected}, found {}", expr.ty),
        ))
    }
}

/// Conservative check that every path through `block` ends in `return`.
fn always_returns(block: &[Stmt]) -> bool {
    block.iter().any(|s| match s {
        Stmt::Return { .. } => true,
        Stmt::If {
            then,
            els: Some(els),
            ..
        } => always_returns(then) && always_returns(els),
        _ => false,
    })
}
