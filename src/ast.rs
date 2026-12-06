//! Untyped syntax tree produced by the parser.

use crate::error::Span;

#[derive(Debug, Clone)]
pub struct Program {
    pub imports: Vec<Import>,
    pub items: Vec<Item>,
}

/// `import "path"` or `import "path" as name`, at the top of a file.
#[derive(Debug, Clone)]
pub struct Import {
    pub path: String,
    /// The name the file uses for the package: the last path segment, or
    /// the one given with `as`.
    pub alias: String,
    pub span: Span,
}

// Items are built once per program and never moved in bulk, so boxing the
// large `Fn` variant would not pay for itself.
#[allow(clippy::large_enum_variant)]
#[derive(Debug, Clone)]
pub enum Item {
    /// A function; also each method of an `impl` block (see [`Owner`]).
    Fn(FnDecl),
    Struct(StructDecl),
    Enum(EnumDecl),
    Trait(TraitDecl),
    /// The header of an `impl` block. Its methods follow it as `Fn` items.
    Impl(ImplDecl),
    /// `capability AllTenants`: a capability of the program's own, which a
    /// function lists after `with` like a built-in one.
    Capability(CapabilityDecl),
}

/// `pub capability AllTenants`.
#[derive(Debug, Clone)]
pub struct CapabilityDecl {
    pub name: String,
    pub public: bool,
    /// The import path of the package that declares it; empty for the main package.
    pub package: String,
    pub span: Span,
}

/// A trait as a bound or an impl names it, with its type arguments:
/// `Show`, `json.ToJson`, `Hole[Part]`.
#[derive(Debug, Clone)]
pub struct TraitRef {
    pub name: String,
    pub args: Vec<TypeExpr>,
    /// The trait's name (after a package prefix).
    pub span: Span,
}

/// `impl[T: Show] Show for Box[T]`: what the block's methods share.
#[derive(Debug, Clone)]
pub struct ImplDecl {
    pub generics: Vec<String>,
    pub bounds: Vec<Vec<TraitRef>>,
    /// The trait implemented, for `impl Trait for Type`.
    pub trait_ref: Option<TraitRef>,
    pub self_ty: TypeExpr,
    pub package: String,
    /// Also each method's [`Owner::impl_span`].
    pub span: Span,
}

/// `trait Show { fn to_string(self) -> String }`. Each method is a function
/// whose type parameters are `Self`, bounded by the trait, then the trait's
/// own (`trait Hole[P]`); a method with a body is a default that impls may
/// leave out.
#[derive(Debug, Clone)]
pub struct TraitDecl {
    pub name: String,
    /// `[P]` in `trait Hole[P]`.
    pub generics: Vec<String>,
    pub public: bool,
    pub package: String,
    pub methods: Vec<FnDecl>,
    pub span: Span,
}

/// What a method belongs to. The parser turns `impl[T] Show for Box[T] {
/// fn to_string(self) -> String = ... }` into a function named
/// `Box.to_string` with the type parameters `[T]`, whose `self` parameter
/// has the type `Box[T]`.
#[derive(Debug, Clone)]
pub struct Owner {
    /// The type the methods are for (`Self` in a trait).
    pub self_ty: TypeExpr,
    /// The trait implemented, for `impl Trait for Type`; the trait itself,
    /// for a trait's own methods.
    pub trait_name: Option<(String, Span)>,
    pub method: String,
    /// Whether the first parameter is `self`: else it is an associated
    /// function, called as `Type.name(...)`.
    pub has_self: bool,
    /// A trait's method without a default body.
    pub required: bool,
    /// The first statement of its `impl` block: methods of one block share it.
    pub impl_span: Span,
}

#[derive(Debug, Clone)]
pub enum TypeExpr {
    /// `Name` or `Name[Arg, ...]`
    Named(String, Vec<TypeExpr>, Span),
    Unit(Span),
    /// `fn(A, B) -> R with E`: a function value.
    Fn {
        params: Vec<TypeExpr>,
        ret: Option<Box<TypeExpr>>,
        effects: Vec<(String, Span)>,
        span: Span,
    },
}

impl TypeExpr {
    pub fn span(&self) -> Span {
        match self {
            TypeExpr::Named(_, _, s) | TypeExpr::Unit(s) | TypeExpr::Fn { span: s, .. } => *s,
        }
    }

    /// The type with `Self` replaced by `with`.
    pub fn replace_self(&self, with: &TypeExpr) -> TypeExpr {
        match self {
            TypeExpr::Named(n, args, _) if n == "Self" && args.is_empty() => with.clone(),
            TypeExpr::Named(n, args, s) => TypeExpr::Named(
                n.clone(),
                args.iter().map(|a| a.replace_self(with)).collect(),
                *s,
            ),
            TypeExpr::Unit(s) => TypeExpr::Unit(*s),
            TypeExpr::Fn {
                params,
                ret,
                effects,
                span,
            } => TypeExpr::Fn {
                params: params.iter().map(|a| a.replace_self(with)).collect(),
                ret: ret.as_ref().map(|r| Box::new(r.replace_self(with))),
                effects: effects.clone(),
                span: *span,
            },
        }
    }
}

#[derive(Debug, Clone)]
pub struct StructDecl {
    pub name: String,
    pub public: bool,
    /// The import path of the package that defines it; empty for the main package.
    pub package: String,
    /// Type parameter names, e.g. `[A, B]`.
    pub generics: Vec<String>,
    /// `derives Eq, Show`: traits to implement from the fields.
    pub derives: Vec<(String, Span)>,
    pub fields: Vec<Field>,
    pub attrs: Vec<Attribute>,
    /// For `struct NewUser = User omit(id)`: where its fields come from. The
    /// parser leaves `fields` empty; `crate::derived` fills them in once
    /// every package is loaded, and then sets this to `None`.
    pub derivation: Option<Derivation>,
    pub span: Span,
}

/// `= User omit(id, created_at) partial`, or `= Order pick(id) + User
/// pick(id as user_id)`: a struct whose fields are copied from other structs
/// (SPEC §4, derived structs).
#[derive(Debug, Clone)]
pub struct Derivation {
    /// The structs the fields come from, joined by `+`: one at least.
    pub parts: Vec<DerivedPart>,
    /// `partial`: each field kept becomes an `Option`.
    pub partial: bool,
}

/// `User pick(id as user_id, email)`: one struct a derived struct copies
/// fields from, and which.
#[derive(Debug, Clone)]
pub struct DerivedPart {
    /// The struct the fields come from, with its type arguments: `Paged[T]`.
    pub source: TypeExpr,
    /// Which of its fields are kept.
    pub selection: Selection,
}

/// Which fields of the source a derived struct keeps.
#[derive(Debug, Clone)]
pub enum Selection {
    /// Every field: `struct Patch = User partial`.
    All,
    /// `omit(id, created_at)`: every field but these.
    Omit(Vec<(String, Span)>),
    /// `pick(id, plan)`: only these.
    Pick(Vec<Picked>),
}

/// A field `pick(...)` keeps: `email`, or `id as user_id`.
#[derive(Debug, Clone)]
pub struct Picked {
    /// The source's field.
    pub name: String,
    pub span: Span,
    /// `as user_id`: the name it has in the derived struct.
    pub rename: Option<(String, Span)>,
}

#[derive(Debug, Clone)]
pub struct Field {
    pub name: String,
    pub ty: TypeExpr,
    pub attrs: Vec<Attribute>,
    pub span: Span,
}

#[derive(Debug, Clone)]
pub struct EnumDecl {
    pub name: String,
    pub public: bool,
    /// The import path of the package that defines it; empty for the main package.
    pub package: String,
    pub generics: Vec<String>,
    /// `derives Eq, Show`: traits to implement from the variants.
    pub derives: Vec<(String, Span)>,
    pub variants: Vec<Variant>,
    pub attrs: Vec<Attribute>,
    pub span: Span,
}

#[derive(Debug, Clone)]
pub struct Variant {
    pub name: String,
    /// Payload fields. Names are optional and currently documentation only.
    pub fields: Vec<(Option<String>, TypeExpr)>,
    pub attrs: Vec<Attribute>,
    pub span: Span,
}

/// `@json(name: "created_at")`, on its own line before a declaration
/// (SPEC §4, attributes). The parser checks that the attribute exists, that
/// it may stand where it does, and that no argument is given twice; what its
/// arguments mean is up to what reads it.
#[derive(Debug, Clone)]
pub struct Attribute {
    /// `json`, without the `@`.
    pub name: String,
    pub args: Vec<AttrArg>,
    /// The `@`.
    pub span: Span,
}

/// `strict`, or `name: "created_at"`.
#[derive(Debug, Clone)]
pub struct AttrArg {
    pub name: String,
    pub value: Option<AttrValue>,
    /// The argument's name.
    pub span: Span,
}

#[derive(Debug, Clone, PartialEq)]
pub enum AttrValue {
    Str(String),
    Int(i64),
    Float(f64),
    Bool(bool),
}

#[derive(Debug, Clone)]
pub struct FnDecl {
    pub name: String,
    pub generics: Vec<String>,
    /// The traits each type parameter must implement: `[T: Show + Eq]`.
    pub bounds: Vec<Vec<TraitRef>>,
    /// For a method: what it belongs to.
    pub owner: Option<Owner>,
    /// Capability variables among the generics, lower-case: `fn map[T, U, e](...)`.
    pub effect_params: Vec<String>,
    pub public: bool,
    pub params: Vec<Param>,
    pub ret: Option<TypeExpr>,
    /// Capabilities declared with `with`, e.g. `with Stdio, Net`.
    pub effects: Vec<(String, Span)>,
    /// `requires` and `ensures` clauses, in source order.
    pub contracts: Vec<Contract>,
    /// For `test "name" { ... }`: the test's name. Tests are compiled only by `ayu test`.
    /// For `bench "name" { ... }` too: the function's own name says which
    /// (see [`FnDecl::is_bench`]), and `ayu bench` compiles those.
    pub test: Option<String>,
    /// Defined in the prelude: compiled only if used, and not listed for holes.
    pub prelude: bool,
    /// `@allow(rule, ...)`, the lint rules it turns off.
    pub attrs: Vec<Attribute>,
    /// The import path of the package that defines it; empty for the main package.
    pub package: String,
    pub body: Expr,
    pub span: Span,
}

impl FnDecl {
    /// A `bench "name" { ... }` block: its name starts with `bench `, which
    /// no function's can.
    pub fn is_bench(&self) -> bool {
        self.test.is_some() && self.name.starts_with("bench ")
    }

    /// The lint rules its `@allow` attributes turn off.
    pub fn allowed(&self) -> impl Iterator<Item = &str> {
        self.attrs
            .iter()
            .filter(|a| a.name == "allow")
            .flat_map(|a| a.args.iter().map(|x| x.name.as_str()))
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ContractKind {
    Requires,
    Ensures,
    /// On a `while` loop: holds before each test of the condition.
    Invariant,
    /// On a `while` loop: an `Int`, at least 0 when the body runs, smaller
    /// after each pass.
    Decreases,
}

#[derive(Debug, Clone)]
pub struct Contract {
    pub kind: ContractKind,
    pub expr: Expr,
    /// The clause's source text, for diagnostics.
    pub text: String,
    pub span: Span,
    /// For `x: T where cond` on the parameter with index `i`: `Some(i + 1)`,
    /// the number of parameters the condition may refer to. A `where` clause
    /// sees only its own parameter and the ones before it.
    pub visible_params: Option<usize>,
}

#[derive(Debug, Clone)]
pub struct Param {
    pub name: String,
    pub ty: TypeExpr,
    pub span: Span,
}

#[derive(Debug, Clone)]
pub struct Block {
    pub stmts: Vec<Stmt>,
    /// The final expression, which is the value of the block.
    pub tail: Option<Box<Expr>>,
    pub span: Span,
}

#[derive(Debug, Clone)]
pub enum Stmt {
    Let {
        name: String,
        mutable: bool,
        ty: Option<TypeExpr>,
        value: Expr,
        span: Span,
    },
    Expr(Expr),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BinOp {
    Add,
    Sub,
    Mul,
    Div,
    Rem,
    Eq,
    Ne,
    Lt,
    Le,
    Gt,
    Ge,
    And,
    Or,
}

impl BinOp {
    /// How the operator is written.
    pub fn symbol(self) -> &'static str {
        match self {
            BinOp::Add => "+",
            BinOp::Sub => "-",
            BinOp::Mul => "*",
            BinOp::Div => "/",
            BinOp::Rem => "%",
            BinOp::Eq => "==",
            BinOp::Ne => "!=",
            BinOp::Lt => "<",
            BinOp::Le => "<=",
            BinOp::Gt => ">",
            BinOp::Ge => ">=",
            BinOp::And => "&&",
            BinOp::Or => "||",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum UnOp {
    Neg,
    Not,
}

#[derive(Debug, Clone)]
pub struct Expr {
    pub kind: ExprKind,
    pub span: Span,
}

#[derive(Debug, Clone)]
pub enum ExprKind {
    Int(i64),
    Float(f64),
    Char(u32),
    Bool(bool),
    Unit,
    Var(String),
    /// `Name` or `Name(args)`: an enum constructor.
    Ctor(String, Vec<Expr>),
    /// `Name { field: value, ... }`
    StructLit(String, Vec<(String, Expr, Span)>),
    Field(Box<Expr>, String),
    Call(String, Vec<Expr>),
    /// `fn(x, y: Int) -> R { body }`: a closure. Unannotated parameter types are inferred.
    Lambda {
        params: Vec<(String, Option<TypeExpr>, Span)>,
        ret: Option<TypeExpr>,
        body: Box<Expr>,
    },
    /// `f(args)` where `f` is any expression other than a plain name.
    Apply(Box<Expr>, Vec<Expr>),
    Unary(UnOp, Box<Expr>),
    Binary(BinOp, Box<Expr>, Box<Expr>),
    Block(Block),
    /// `else` is either a block expression or another `if`.
    If(Box<Expr>, Block, Option<Box<Expr>>),
    Match(Box<Expr>, Vec<Arm>),
    /// `while cond invariant ... decreases ... { body }`
    While(Box<Expr>, Vec<Contract>, Block),
    /// `for p in xs { body }`: runs the body for each element of a list, a
    /// map (its `(key, value)` pairs) or a range, or for each value received
    /// from a channel until it is closed and empty. The pattern must match
    /// every element: a name, `_` or a tuple of those.
    For(Pattern, Box<Expr>, Block),
    Return(Option<Box<Expr>>),
    /// `break`: leaves the innermost loop.
    Break,
    /// `continue`: goes on with the next round of the innermost loop.
    Continue,
    Assign(String, Box<Expr>),
    /// `?name`: a typed hole, an expression still to be written.
    Hole(String),
    /// `expr?`: the value inside `Ok` / `Some`, or return the `Err` / `None`.
    Try(Box<Expr>),
    /// `select { v = ch.recv() => body, ..., else => body }`: waits until one
    /// of the channels has a value (or, with `else`, runs `else` if none has).
    /// `cancelled() => body` runs when none has and the task is cancelled.
    Select {
        arms: Vec<SelectArm>,
        default: Option<Box<Expr>>,
        cancelled: Option<Box<Expr>>,
    },
    /// `"text"`.
    Str(String),
    /// `"a ${x} b"`: literal parts (as `Str`) and interpolated expressions, in order.
    Template(Vec<Expr>),
    /// `t"a ${x} b"`, a template literal: the text around the holes (always
    /// one more than the holes) and the holes. It is a value of the type
    /// expected there, which implements the prelude's `Template` (SPEC §4).
    TemplateLit(Vec<String>, Vec<Expr>),
    /// `value.name(args)`: for now only the builtin methods of `Task` and `Chan`.
    Method(Box<Expr>, String, Vec<Expr>),
    /// `school { ... }`: waits, at its end, for every task spawned directly inside.
    /// With `school(deadline_ms: ms) { ... }`, the deadline: its tasks are
    /// cancelled when it passes.
    School(Box<Expr>, Option<Box<Expr>>),
    /// `measure { ... }`, in a `bench` block: the part `ayu bench` times,
    /// run as many times as it asks for.
    Measure(Box<Expr>),
    /// `spawn f(args)`: runs the call on a new thread and yields a `Task`.
    Spawn(String, Vec<Expr>),
}

#[derive(Debug, Clone)]
pub struct SelectArm {
    /// `v` in `v = ch.recv() => ...`.
    pub bind: Option<String>,
    /// `ch.closed() => ...` rather than a receive.
    pub closed: bool,
    pub chan: Expr,
    pub body: Expr,
    pub span: Span,
}

#[derive(Debug, Clone)]
pub struct Arm {
    pub pat: Pattern,
    pub guard: Option<Expr>,
    pub body: Expr,
    pub span: Span,
}

#[derive(Debug, Clone)]
pub struct Pattern {
    pub kind: PatternKind,
    pub span: Span,
}

#[derive(Debug, Clone)]
pub enum PatternKind {
    Wild,
    Bind(String),
    Int(i64),
    Char(u32),
    Bool(bool),
    Str(String),
    Ctor(String, Vec<Pattern>),
    /// `Point { x, y: 0 }`: a struct taken apart, naming every field. A
    /// field written alone (`x`) is `x: x`.
    Struct(String, Vec<(String, Pattern, Span)>),
}

impl Expr {
    /// Calls `f` on this expression and then on every expression inside
    /// it, each of which `f` may change.
    pub fn walk_mut(&mut self, f: &mut dyn FnMut(&mut Expr)) {
        f(self);
        let block = |b: &mut Block, f: &mut dyn FnMut(&mut Expr)| {
            for s in &mut b.stmts {
                match s {
                    Stmt::Let { value, .. } => value.walk_mut(f),
                    Stmt::Expr(e) => e.walk_mut(f),
                }
            }
            if let Some(t) = &mut b.tail {
                t.walk_mut(f);
            }
        };
        match &mut self.kind {
            ExprKind::Int(_)
            | ExprKind::Float(_)
            | ExprKind::Char(_)
            | ExprKind::Bool(_)
            | ExprKind::Unit
            | ExprKind::Var(_)
            | ExprKind::Hole(_)
            | ExprKind::Break
            | ExprKind::Continue
            | ExprKind::Str(_)
            | ExprKind::Return(None) => {}
            ExprKind::Ctor(_, args)
            | ExprKind::Call(_, args)
            | ExprKind::Spawn(_, args)
            | ExprKind::Template(args)
            | ExprKind::TemplateLit(_, args) => args.iter_mut().for_each(|a| a.walk_mut(f)),
            ExprKind::StructLit(_, fields) => fields.iter_mut().for_each(|(_, v, _)| v.walk_mut(f)),
            ExprKind::Field(x, _)
            | ExprKind::Unary(_, x)
            | ExprKind::Assign(_, x)
            | ExprKind::Try(x)
            | ExprKind::School(x, None)
            | ExprKind::Measure(x)
            | ExprKind::Return(Some(x))
            | ExprKind::Lambda { body: x, .. } => x.walk_mut(f),
            ExprKind::Apply(x, args) | ExprKind::Method(x, _, args) => {
                x.walk_mut(f);
                args.iter_mut().for_each(|a| a.walk_mut(f));
            }
            ExprKind::Binary(_, a, b) | ExprKind::School(a, Some(b)) => {
                a.walk_mut(f);
                b.walk_mut(f);
            }
            ExprKind::Block(b) => block(b, f),
            ExprKind::If(c, then, other) => {
                c.walk_mut(f);
                block(then, f);
                if let Some(o) = other {
                    o.walk_mut(f);
                }
            }
            ExprKind::Match(x, arms) => {
                x.walk_mut(f);
                for arm in arms {
                    if let Some(g) = &mut arm.guard {
                        g.walk_mut(f);
                    }
                    arm.body.walk_mut(f);
                }
            }
            ExprKind::While(c, contracts, b) => {
                c.walk_mut(f);
                for k in contracts {
                    k.expr.walk_mut(f);
                }
                block(b, f);
            }
            ExprKind::For(_, c, b) => {
                c.walk_mut(f);
                block(b, f);
            }
            ExprKind::Select {
                arms,
                default,
                cancelled,
            } => {
                for arm in arms {
                    arm.chan.walk_mut(f);
                    arm.body.walk_mut(f);
                }
                for d in default.iter_mut().chain(cancelled) {
                    d.walk_mut(f);
                }
            }
        }
    }
}
