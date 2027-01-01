//! Untyped syntax tree produced by the parser.

use crate::error::Span;

#[derive(Debug, Clone)]
pub struct Program {
    /// `@experimental(markup)` at the top of the file: the experimental
    /// features it turns on for itself (SPEC §13.9), as written.
    pub experimental: Vec<(String, Span)>,
    /// Of a program that is loaded, the style sheets it imports.
    pub imports: Vec<Import>,
    pub items: Vec<Item>,
    /// Names in markup that hide `self`'s, for `ayu lint` (`crate::tags`).
    pub hides: Vec<crate::tags::Hide>,
    /// Of a file that was parsed, or of a program whose files all were: what
    /// tells whether a function's check can be the last one's
    /// (`crate::checked`).
    pub texts: Option<Texts>,
}

/// A program's text in two kinds, each hashed: the bodies of the functions
/// that are checked once each, and everything else (types, signatures,
/// impls, the bodies of generic functions). A change to the second kind can
/// change what any body means; a change to a body changes that body only.
#[derive(Debug, Clone, Default)]
pub struct Texts {
    pub rest: u64,
    pub bodies: Vec<FnBody>,
}

/// The body of a function that is not generic, as written.
#[derive(Debug, Clone)]
pub struct FnBody {
    /// The function's [`FnDecl::span`] and name.
    pub span: Span,
    pub name: String,
    /// Of its tokens, its name, and which of the file's bodies it is.
    pub key: u64,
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
    /// Capability variables, those of a struct's: `impl[e] Routes[e]`.
    pub effect_params: Vec<String>,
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
    /// The first line of its doc comment (`///`), which an error about a
    /// type that does not implement it shows; empty without one.
    pub about: String,
    /// Of the prelude.
    pub prelude: bool,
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
    /// Written `pub fn` in a type's own `impl` block: for other packages
    /// to call (SPEC §13.1). Never for a trait's methods, which are as
    /// public as the trait.
    pub public: bool,
    /// Written by a `derives`, not in the source. A function of a type's own
    /// `impl` that the program also writes is the program's (SPEC §4,
    /// "What a `derives` writes"): [`crate::derive::yielded`].
    pub derived: bool,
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
    /// A capability variable, `[e]` (at most one): what the functions in
    /// its fields need, `fn(Request) -> Response with e`.
    pub effect_params: Vec<String>,
    /// `derives Eq, Show`: traits to implement from the fields.
    pub derives: Vec<(String, Span)>,
    pub fields: Vec<Field>,
    /// `where cond` after the fields: what holds of every value of the type,
    /// over its fields, one clause for each part joined by `&&`. The parser adds a function that checks
    /// them (see [`invariant_fn`]); each value built is passed to it.
    pub invariants: Vec<Contract>,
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
    /// Payload fields. A named one may be labelled where a value is built
    /// or taken apart (`Work(how: "fast")`, `Work(how: h)`).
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
    /// A type, named as the file means it (`path.Billing` for a package's):
    /// only `@table(in: Billing)` takes one.
    Type(String),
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
    /// For a test with cases, its `case` blocks, in order; its body is then
    /// its `each case` block, which runs one of them where it says `run
    /// case` (and is `{ run case() }` where the test writes none).
    pub cases: Vec<CaseDecl>,
    /// What `crate::lower_cases` made of a test's case: its `each case`, or
    /// the case itself.
    pub case_of: Option<Box<CaseOf>>,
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
    /// `same as f`: the function gives what `f` gives, for every argument
    /// its `requires` allows. `expr` is `f`'s name.
    Same,
    /// `cost n * log(n) where n = xs.len()`: how the work of a call grows
    /// with the sizes of its input. `expr` is a block of the sizes as `let`s
    /// and the growth; `ayu test` measures it (SPEC §7.1, `cost`).
    Cost,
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

/// What `crate::lower_cases` made a function of: a test's case, or its
/// `each case` around that case.
#[derive(Debug, Clone)]
pub struct CaseOf {
    /// The test's place among the tests with cases.
    pub test: u32,
    /// The case's place in its test.
    pub case: u32,
    pub test_name: String,
    pub case_name: String,
    /// The case takes a value.
    pub takes_value: bool,
    /// The case has `for` inputs.
    pub has_for: bool,
    /// The case itself (`body:i:j`), not its `each case` (`case:i:j`).
    pub body: bool,
}

/// `case "name" [(b: T)] [for x: T, ...] { ... }` in a test: what the test's
/// `each case` runs where it says `run case`. `param` takes the value `run
/// case` gives; `inputs` are generated, as a test's `for` inputs are.
#[derive(Debug, Clone)]
pub struct CaseDecl {
    pub name: String,
    pub param: Option<Param>,
    pub inputs: Vec<Param>,
    pub body: Block,
    pub span: Span,
}

#[derive(Debug, Clone)]
pub struct Param {
    pub name: String,
    pub ty: TypeExpr,
    pub span: Span,
    /// Written after `*` in the declaration: every call passes it with its
    /// name as a label, `f(x, scale: 2)`. The others are passed by position.
    pub labelled: bool,
    /// Marked `given`, in a part's `view`: its tag may leave it out, and it is
    /// what an `<ayu:give>` around the tag gives (see [`crate::given`]).
    pub given: bool,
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
    /// `[a, b, c]`: a list literal, `Cons(a, Cons(b, Cons(c, Nil)))` with
    /// the elements side by side, so that a long one is no deeper than a
    /// short one.
    List(Vec<Expr>),
    /// `Name { field: value, ... }`
    StructLit(String, Vec<(String, Expr, Span)>),
    Field(Box<Expr>, String),
    Call(String, Vec<Expr>),
    /// `fn(x, y: Int) -> R with E { body }`: a closure. Unannotated parameter types are
    /// inferred, and so are its capabilities when it has no `with` (`effects` is empty).
    Lambda {
        params: Vec<(String, Option<TypeExpr>, Span)>,
        ret: Option<TypeExpr>,
        effects: Vec<(String, Span)>,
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
    /// `run case(v)` or `run case()`, once in a test's `each case`: runs one
    /// of its cases, with the value.
    RunCase(Option<Box<Expr>>),
    /// What `run case(v)` becomes once `lower_cases` has made each case a
    /// test of its own: the host runs case `case`'s body (`body:i:j`) with
    /// `v`, of type `param`, and goes on whether it fails or not.
    CaseRun {
        test: u32,
        case: u32,
        value: Option<Box<Expr>>,
        param: Option<Box<TypeExpr>>,
    },
    /// In a case's body, the value `run case(v)` gave, of the type.
    CaseValue(Box<TypeExpr>),
    /// `break`: leaves the innermost loop.
    Break,
    /// `continue`: goes on with the next round of the innermost loop.
    Continue,
    Assign(String, Box<Expr>),
    /// `?name`: a typed hole, an expression still to be written.
    Hole(String),
    /// `expr?`: the value inside `Ok` / `Some`, or return the `Err` / `None`.
    Try(Box<Expr>),
    /// `select { let v = ch.recv() => body, ..., _ => body }`: waits until one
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
    /// With `school(deadline: d) { ... }`, the deadline: its tasks are
    /// cancelled when it passes.
    School(Box<Expr>, Option<Box<Expr>>),
    /// `measure { ... }`, in a `bench` block: the part `ayu bench` times,
    /// run as many times as it asks for.
    Measure(Box<Expr>),
    /// `spawn f(args)`: runs the call on a new thread and yields a `Task`.
    Spawn(String, Vec<Expr>),
    /// `scale: 2` among the arguments of a call: the argument of a labelled
    /// parameter. The type checker checks the labels against the
    /// declaration ([`check_labels`]) and drops them.
    Labelled(String, Box<Expr>),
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
    /// `[]`, `[a, b]`, `[first, ..rest]`, `[..init, last]`: an array or a
    /// slice taken apart. `rest` is what `..name` binds (`None` inside for
    /// `..` alone), a slice of the elements between `front` and `back`; without
    /// it the pattern is of exactly `front.len()` elements.
    /// In a box, so that a pattern, and what holds one, is no larger for it.
    Seq(Box<SeqPattern>),
    /// `how: p`, a field of a variant named as its declaration names it
    /// (`Work(how: h)`): only inside a `Ctor`'s fields.
    Labelled(String, Box<Pattern>),
}

#[derive(Debug, Clone)]
pub struct SeqPattern {
    pub front: Vec<Pattern>,
    pub rest: Option<Option<String>>,
    pub back: Vec<Pattern>,
}

impl Expr {
    /// Calls `f` on this expression and then on every expression inside
    /// it, each of which `f` may change.
    pub fn walk_mut(&mut self, f: &mut dyn FnMut(&mut Expr)) {
        f(self);
        self.each_child_mut(&mut |c| c.walk_mut(f));
    }

    /// Calls `f` on each expression directly inside this one.
    pub fn each_child_mut(&mut self, f: &mut dyn FnMut(&mut Expr)) {
        let block = |b: &mut Block, f: &mut dyn FnMut(&mut Expr)| {
            for s in &mut b.stmts {
                match s {
                    Stmt::Let { value, .. } => f(value),
                    Stmt::Expr(e) => f(e),
                }
            }
            if let Some(t) = &mut b.tail {
                f(t);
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
            | ExprKind::Return(None)
            | ExprKind::RunCase(None)
            | ExprKind::CaseRun { value: None, .. }
            | ExprKind::CaseValue(_) => {}
            ExprKind::Ctor(_, args)
            | ExprKind::List(args)
            | ExprKind::Call(_, args)
            | ExprKind::Spawn(_, args)
            | ExprKind::Template(args)
            | ExprKind::TemplateLit(_, args) => args.iter_mut().for_each(f),
            ExprKind::StructLit(_, fields) => fields.iter_mut().for_each(|(_, v, _)| f(v)),
            ExprKind::Field(x, _)
            | ExprKind::Unary(_, x)
            | ExprKind::Assign(_, x)
            | ExprKind::Try(x)
            | ExprKind::School(x, None)
            | ExprKind::Measure(x)
            | ExprKind::Return(Some(x))
            | ExprKind::RunCase(Some(x))
            | ExprKind::CaseRun { value: Some(x), .. }
            | ExprKind::Labelled(_, x)
            | ExprKind::Lambda { body: x, .. } => f(x),
            ExprKind::Apply(x, args) | ExprKind::Method(x, _, args) => {
                f(x);
                args.iter_mut().for_each(f);
            }
            ExprKind::Binary(_, a, b) | ExprKind::School(a, Some(b)) => {
                f(a);
                f(b);
            }
            ExprKind::Block(b) => block(b, f),
            ExprKind::If(c, then, other) => {
                f(c);
                block(then, f);
                if let Some(o) = other {
                    f(o);
                }
            }
            ExprKind::Match(x, arms) => {
                f(x);
                for arm in arms {
                    if let Some(g) = &mut arm.guard {
                        f(g);
                    }
                    f(&mut arm.body);
                }
            }
            ExprKind::While(c, contracts, b) => {
                f(c);
                for k in contracts {
                    f(&mut k.expr);
                }
                block(b, f);
            }
            ExprKind::For(_, c, b) => {
                f(c);
                block(b, f);
            }
            ExprKind::Select {
                arms,
                default,
                cancelled,
            } => {
                for arm in arms {
                    f(&mut arm.chan);
                    f(&mut arm.body);
                }
                for d in default.iter_mut().chain(cancelled) {
                    f(d);
                }
            }
        }
    }
}

/// The label of an argument written `name: value`.
pub fn label_of(arg: &Expr) -> Option<&str> {
    match &arg.kind {
        ExprKind::Labelled(name, _) => Some(name),
        _ => None,
    }
}

/// The arguments without their labels, in the order written. Once
/// [`check_labels`] has accepted them, that is the order of the parameters.
pub fn unlabelled(args: &[Expr]) -> Vec<Expr> {
    args.iter()
        .map(|a| match &a.kind {
            ExprKind::Labelled(_, x) => (**x).clone(),
            _ => a.clone(),
        })
        .collect()
}

/// A call of `callee` as its declaration says to write it, for a message:
/// `div(other, scale: ..., round: ...)`.
fn call_shape(callee: &str, params: &[(&str, bool)]) -> String {
    let shown: Vec<String> = params
        .iter()
        .map(|(n, labelled)| {
            if *labelled {
                format!("{n}: ...")
            } else {
                n.to_string()
            }
        })
        .collect();
    format!("{callee}({})", shown.join(", "))
}

/// How many single-byte edits make `a` into `b` (names are ASCII).
fn edit_distance(a: &str, b: &str) -> usize {
    let b = b.as_bytes();
    let mut row: Vec<usize> = (0..=b.len()).collect();
    for (i, ca) in a.bytes().enumerate() {
        let mut diag = row[0];
        row[0] = i + 1;
        for (j, cb) in b.iter().enumerate() {
            let next = (diag + usize::from(ca != *cb))
                .min(row[j] + 1)
                .min(row[j + 1] + 1);
            diag = row[j + 1];
            row[j + 1] = next;
        }
    }
    row[b.len()]
}

/// Checks the arguments of a call of `callee` against its parameters, each
/// a name and whether it is labelled (SPEC §6, "Labelled parameters"): the
/// positional ones come first and are written without a label, then each
/// labelled one with its label, in the order of the declaration. So each
/// call has one way to be written, and the arguments without their labels
/// are in the order of the parameters. `span` is the call's, for an error
/// about the call as a whole.
pub fn check_labels(
    callee: &str,
    params: &[(&str, bool)],
    args: &[Expr],
    span: Span,
) -> Result<(), crate::error::CompileError> {
    use crate::error::CompileError;
    let shape = || call_shape(callee, params);
    let count = || {
        CompileError::new(
            span,
            format!(
                "'{callee}' takes {} argument(s), but {} were given",
                params.len(),
                args.len()
            ),
        )
    };
    let required = |at: Span, name: &str| {
        CompileError::new(
            at,
            format!(
                "`{name}:` is required: `{callee}` takes it by its label, as in `{}`",
                shape()
            ),
        )
    };
    // The parameter the next argument is for.
    let mut next = 0;
    for (k, arg) in args.iter().enumerate() {
        let Some(label) = label_of(arg) else {
            match params.get(next) {
                None => return Err(count()),
                Some((name, true)) => return Err(required(arg.span, name)),
                Some((_, false)) => {
                    next += 1;
                    continue;
                }
            }
        };
        let Some(at) = params.iter().position(|(n, _)| *n == label) else {
            let labels: Vec<&str> = params.iter().filter(|(_, l)| *l).map(|(n, _)| *n).collect();
            let close = labels
                .iter()
                .map(|n| (edit_distance(n, label), *n))
                .filter(|(d, n)| *d <= (n.len().max(label.len()) / 3).max(1))
                .min_by_key(|(d, _)| *d);
            let hint = match (close, labels.as_slice()) {
                (Some((_, n)), _) => format!("; did you mean `{n}:`?"),
                (None, []) => format!("; it takes its arguments by position: `{}`", shape()),
                (None, _) => {
                    let shown: Vec<String> = labels.iter().map(|n| format!("`{n}:`")).collect();
                    format!("; its labels are {}", shown.join(", "))
                }
            };
            return Err(CompileError::new(
                arg.span,
                format!("'{callee}' has no parameter `{label}`{hint}"),
            ));
        };
        if !params[at].1 {
            return Err(CompileError::new(
                arg.span,
                format!(
                    "`{label}` is passed by position: write the argument without `{label}:`, as in `{}`",
                    shape()
                ),
            ));
        }
        if at < next {
            return Err(CompileError::new(
                arg.span,
                format!("`{label}:` is given twice"),
            ));
        }
        if at > next {
            let (want, labelled) = params[next];
            if !labelled {
                return Err(CompileError::new(
                    arg.span,
                    format!(
                        "`{want}` is missing before `{label}:`: the arguments passed by position come first, as in `{}`",
                        shape()
                    ),
                ));
            }
            // `want` is given later: the order is wrong. If not, it is missing.
            if args[k + 1..].iter().any(|a| label_of(a) == Some(want)) {
                return Err(CompileError::new(
                    arg.span,
                    format!(
                        "`{want}:` comes before `{label}:`: labelled arguments are written in the order `{callee}` declares them, as in `{}`",
                        shape()
                    ),
                ));
            }
            return Err(required(arg.span, want));
        }
        next += 1;
    }
    match params.get(next) {
        Some((name, true)) => Err(required(span, name)),
        Some((_, false)) => Err(count()),
        None => Ok(()),
    }
}

/// The name of the function that checks a struct's invariants, for the
/// struct's own name: no program can write it.
pub fn invariant_fn(name: &str) -> String {
    format!("invariant {name}")
}
