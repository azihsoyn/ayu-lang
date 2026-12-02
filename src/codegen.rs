//! Emits a WebAssembly binary module from the typed IR.
//!
//! Value representation:
//! - `int`  -> i64
//! - `bool` -> i32 (0 or 1)
//! - `()`   -> no value
//!
//! Builtins are imported from the `env` module, and only when used.

use crate::ast::{BinOp, Type, UnOp};
use crate::typeck::*;
use wasm_encoder::{
    BlockType, CodeSection, EntityType, ExportKind, ExportSection, Function, FunctionSection,
    ImportSection, InstructionSink, Module, TypeSection, ValType,
};

pub const IMPORT_MODULE: &str = "env";

fn val_type(ty: Type) -> Option<ValType> {
    match ty {
        Type::Int => Some(ValType::I64),
        Type::Bool => Some(ValType::I32),
        Type::Unit => None,
    }
}

pub fn generate(program: &TProgram) -> Vec<u8> {
    let used_builtins: Vec<Builtin> = Builtin::ALL
        .into_iter()
        .filter(|b| program.funcs.iter().any(|f| uses_builtin(&f.body, *b)))
        .collect();

    let mut types = TypeSection::new();
    let mut imports = ImportSection::new();
    let mut functions = FunctionSection::new();
    let mut exports = ExportSection::new();
    let mut codes = CodeSection::new();

    // One type entry per function for simplicity; deduplication can come later.
    let mut next_type = 0u32;
    let mut add_type = |types: &mut TypeSection, params: &[Type], ret: Type| {
        let params: Vec<ValType> = params.iter().filter_map(|t| val_type(*t)).collect();
        types.ty().function(params, val_type(ret));
        next_type += 1;
        next_type - 1
    };

    for b in &used_builtins {
        let ty = add_type(&mut types, b.params(), b.ret());
        imports.import(IMPORT_MODULE, b.name(), EntityType::Function(ty));
    }

    let ctx = Ctx {
        import_count: used_builtins.len() as u32,
        used_builtins: &used_builtins,
    };

    for (i, f) in program.funcs.iter().enumerate() {
        let ty = add_type(&mut types, &f.params, f.ret);
        functions.function(ty);
        if f.public {
            exports.export(&f.name, ExportKind::Func, ctx.import_count + i as u32);
        }

        let locals: Vec<(u32, ValType)> = f
            .locals
            .iter()
            .filter_map(|t| val_type(*t))
            .map(|v| (1, v))
            .collect();
        let mut func = Function::new(locals);
        {
            let mut sink = func.instructions();
            for s in &f.body {
                ctx.stmt(&mut sink, s);
            }
            if f.ret != Type::Unit {
                // The type checker guarantees every path returns; this keeps the validator happy.
                sink.unreachable();
            }
            sink.end();
        }
        codes.function(&func);
    }

    let mut module = Module::new();
    module.section(&types);
    if !used_builtins.is_empty() {
        module.section(&imports);
    }
    module.section(&functions);
    module.section(&exports);
    module.section(&codes);
    module.finish()
}

struct Ctx<'a> {
    import_count: u32,
    used_builtins: &'a [Builtin],
}

impl Ctx<'_> {
    fn func_index(&self, callee: Callee) -> u32 {
        match callee {
            Callee::User(i) => self.import_count + i as u32,
            Callee::Builtin(b) => self.used_builtins.iter().position(|u| *u == b).unwrap() as u32,
        }
    }

    fn stmt(&self, sink: &mut InstructionSink<'_>, stmt: &TStmt) {
        match stmt {
            TStmt::SetLocal(idx, value) => {
                self.expr(sink, value);
                sink.local_set(*idx);
            }
            TStmt::If(cond, then, els) => {
                self.expr(sink, cond);
                sink.if_(BlockType::Empty);
                for s in then {
                    self.stmt(sink, s);
                }
                if !els.is_empty() {
                    sink.else_();
                    for s in els {
                        self.stmt(sink, s);
                    }
                }
                sink.end();
            }
            TStmt::While(cond, body) => {
                // block $exit
                //   loop $continue
                //     br_if $exit (!cond)
                //     body
                //     br $continue
                sink.block(BlockType::Empty);
                sink.loop_(BlockType::Empty);
                self.expr(sink, cond);
                sink.i32_eqz();
                sink.br_if(1);
                for s in body {
                    self.stmt(sink, s);
                }
                sink.br(0);
                sink.end();
                sink.end();
            }
            TStmt::Return(value) => {
                if let Some(v) = value {
                    self.expr(sink, v);
                }
                sink.return_();
            }
            TStmt::Expr(e) => {
                self.expr(sink, e);
                if e.ty != Type::Unit {
                    sink.drop();
                }
            }
        }
    }

    fn expr(&self, sink: &mut InstructionSink<'_>, expr: &TExpr) {
        match &expr.kind {
            TExprKind::Int(n) => {
                sink.i64_const(*n);
            }
            TExprKind::Bool(b) => {
                sink.i32_const(*b as i32);
            }
            TExprKind::Local(idx) => {
                sink.local_get(*idx);
            }
            TExprKind::Unary(UnOp::Neg, operand) => {
                sink.i64_const(0);
                self.expr(sink, operand);
                sink.i64_sub();
            }
            TExprKind::Unary(UnOp::Not, operand) => {
                self.expr(sink, operand);
                sink.i32_eqz();
            }
            TExprKind::Binary(BinOp::And, lhs, rhs) => {
                // Short-circuit: lhs ? rhs : false
                self.expr(sink, lhs);
                sink.if_(BlockType::Result(ValType::I32));
                self.expr(sink, rhs);
                sink.else_();
                sink.i32_const(0);
                sink.end();
            }
            TExprKind::Binary(BinOp::Or, lhs, rhs) => {
                // Short-circuit: lhs ? true : rhs
                self.expr(sink, lhs);
                sink.if_(BlockType::Result(ValType::I32));
                sink.i32_const(1);
                sink.else_();
                self.expr(sink, rhs);
                sink.end();
            }
            TExprKind::Binary(op, lhs, rhs) => {
                self.expr(sink, lhs);
                self.expr(sink, rhs);
                let is_bool = lhs.ty == Type::Bool;
                match (op, is_bool) {
                    (BinOp::Add, _) => sink.i64_add(),
                    (BinOp::Sub, _) => sink.i64_sub(),
                    (BinOp::Mul, _) => sink.i64_mul(),
                    (BinOp::Div, _) => sink.i64_div_s(),
                    (BinOp::Rem, _) => sink.i64_rem_s(),
                    (BinOp::Lt, _) => sink.i64_lt_s(),
                    (BinOp::Le, _) => sink.i64_le_s(),
                    (BinOp::Gt, _) => sink.i64_gt_s(),
                    (BinOp::Ge, _) => sink.i64_ge_s(),
                    (BinOp::Eq, false) => sink.i64_eq(),
                    (BinOp::Ne, false) => sink.i64_ne(),
                    (BinOp::Eq, true) => sink.i32_eq(),
                    (BinOp::Ne, true) => sink.i32_ne(),
                    (BinOp::And | BinOp::Or, _) => unreachable!(),
                };
            }
            TExprKind::Call(callee, args) => {
                for a in args {
                    self.expr(sink, a);
                }
                sink.call(self.func_index(*callee));
            }
        }
    }
}

fn uses_builtin(stmts: &[TStmt], b: Builtin) -> bool {
    fn in_expr(e: &TExpr, b: Builtin) -> bool {
        match &e.kind {
            TExprKind::Int(_) | TExprKind::Bool(_) | TExprKind::Local(_) => false,
            TExprKind::Unary(_, x) => in_expr(x, b),
            TExprKind::Binary(_, l, r) => in_expr(l, b) || in_expr(r, b),
            TExprKind::Call(c, args) => {
                *c == Callee::Builtin(b) || args.iter().any(|a| in_expr(a, b))
            }
        }
    }
    stmts.iter().any(|s| match s {
        TStmt::SetLocal(_, e) | TStmt::Expr(e) | TStmt::Return(Some(e)) => in_expr(e, b),
        TStmt::Return(None) => false,
        TStmt::If(c, t, e) => in_expr(c, b) || uses_builtin(t, b) || uses_builtin(e, b),
        TStmt::While(c, body) => in_expr(c, b) || uses_builtin(body, b),
    })
}
