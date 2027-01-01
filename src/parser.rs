//! Recursive descent parser.

use crate::ast::*;
use crate::error::{CompileError, Span};
use crate::lexer::{self, Tok, Token, snake_case, upper_camel_case};
use std::collections::HashMap;

type PResult<T> = Result<T, CompileError>;
type Bounds = Vec<Vec<TraitRef>>;

/// The attributes of markup that hold an address, which `std/html`'s
/// `address_of` checks when it is worked out (SPEC §10.4, "Addresses in
/// markup"); `attr` in std/html names the same ones.
pub const URL_ATTRS: [&str; 6] = ["href", "xlink:href", "src", "data", "action", "formaction"];

/// The words of Ayu's own in markup, which HTML does not have: written after
/// `ayu:` (`ayu:oncheck=${Toggled}`), so that none reads as HTML's.
const OWN_ATTRS: [&str; 4] = ["oncheck", "onfile", "onform", "prevent"];

/// The function of `std/html` that reads what the event `ev` says, for one
/// that says more than that it happened.
fn event_value(ev: &str) -> Option<&'static str> {
    match ev {
        "keydown" | "keyup" => Some("on_key_event"),
        "pointerdown" | "pointermove" | "pointerup" => Some("on_pointer_event"),
        _ => None,
    }
}

/// The body of a trait method that has none: a hole no program can write.
pub const TRAIT_NO_BODY: &str = " required";
/// The body of `extern "module" fn ...`: a hole no program can write, named
/// after the import's module (the text after this prefix).
pub const EXTERN_BODY: &str = " extern ";
/// The name of a parameter written as a pattern, before its place: one no
/// program can write.
pub const PARAM_PREFIX: &str = " param ";
/// The words that start an item but are not keywords to the lexer; like
/// keywords, none of them is a name (SPEC §3).
pub const RESERVED: [&str; 9] = [
    "bench",
    "capability",
    "const",
    "extern",
    "impl",
    "import",
    "newtype",
    "test",
    "trait",
];

/// Words with a meaning in some places only, and names everywhere else:
/// `as` in an import, `derives` after a type, `pick` and `omit` in a type
/// made from another, `self` as a method's receiver. A test holds the list
/// to the words the parser compares names with.
pub const CONTEXTUAL: [&str; 18] = [
    "as",
    "case",
    "cost",
    "derives",
    "each",
    "experimental",
    "given",
    "key",
    "linear",
    "measure",
    "omit",
    "opaque",
    "partial",
    "pick",
    "private",
    "run",
    "same",
    "self",
];

/// The words before `struct` or `enum` that say what kind of type it is
/// (`opaque struct`, `linear struct`), in the order they are written.
pub const TYPE_MODIFIERS: [&str; 2] = ["opaque", "linear"];
/// The value a select arm receives, when its `let` takes it apart.
const SELECT_VALUE: &str = " select value ";
/// `linear struct` and `linear enum` are kept as this attribute, which no
/// program can write (see `crate::linear`).
pub const LINEAR_ATTR: &str = " linear";
/// `opaque struct` and `opaque enum`, kept as an attribute no program can
/// write: outside its package, the type's insides are hidden.
pub const OPAQUE_ATTR: &str = " opaque";
/// `const max_rows: Int = 100`, which the parser reads as `fn max_rows() ->
/// Int = 100` with this attribute: the type checker holds its value to a
/// constant expression, and a name that is a constant reads it without
/// parentheses (SPEC §6, "Constants").
pub const CONST_ATTR: &str = " const";
/// `private name: T`, a field hidden outside its package, kept the same way.
pub const PRIVATE_ATTR: &str = " private";
/// `newtype UserId = Int`, which the parser reads as `enum UserId {
/// UserId(Int) }` with this attribute: a distinct type that
/// `crate::typeck::erase_newtypes` turns back into its base type once the
/// program is checked, so it costs nothing at run time (SPEC §4).
pub const NEWTYPE_ATTR: &str = " newtype";
/// A type of the prelude, marked by `crate::add_prelude`: an `opaque` one
/// is hidden from every package but the prelude, though the prelude's items
/// sit in the main package.
pub const PRELUDE_ATTR: &str = " prelude";
/// A function of an imported package whose `same as` `ayu test` tests as it
/// tests the main package's: `ayu diff --inputs` marks the new version of
/// each function it compares with its old one (`crate::diff_inputs`).
pub const SAME_AS_TESTED_ATTR: &str = " same as tested";

/// How deeply the source may nest (SPEC §3): brackets, blocks, types,
/// patterns and prefix operators, each level one. The parser and every stage
/// after it walk the tree by recursion, so this keeps them within their stack.
pub const MAX_NESTING: usize = 128;

/// How deep one expression's tree may grow where the source does not nest:
/// each binary operator, call or field after a value, `|>` and
/// `else if` of a chain is a level of the tree (SPEC §3). A list literal is
/// one level, however many elements it has.
pub const MAX_HEIGHT: usize = 256;

/// The error past [`MAX_NESTING`].
fn too_deep(span: Span) -> CompileError {
    CompileError::new(
        span,
        format!(
            "nested too deeply: more than {MAX_NESTING} levels of `(`, `[`, `{{`, types or patterns; split it into named parts"
        ),
    )
}

/// The error past [`MAX_HEIGHT`].
fn too_tall(span: Span) -> CompileError {
    CompileError::new(
        span,
        format!(
            "expression nested too deeply: more than {MAX_HEIGHT} levels, counting each operator, call and `else if` of a chain as one; split it into named parts"
        ),
    )
}

/// How many expressions deep `e` is, 1 for one with none inside; blocks and
/// arms add no level. A chain checks its height with it ([`Parser::link`]).
fn height(e: &Expr) -> usize {
    fn all<'a>(es: impl IntoIterator<Item = &'a Expr>) -> usize {
        es.into_iter().map(height).max().unwrap_or(0)
    }
    let block = block_height;
    1 + match &e.kind {
        ExprKind::Int(_)
        | ExprKind::Float(_)
        | ExprKind::Char(_)
        | ExprKind::Bool(_)
        | ExprKind::Unit
        | ExprKind::Var(_)
        | ExprKind::Hole(_)
        | ExprKind::CaseValue(_)
        | ExprKind::Break
        | ExprKind::Continue
        | ExprKind::Str(_) => 0,
        ExprKind::Ctor(_, args)
        | ExprKind::List(args)
        | ExprKind::Call(_, args)
        | ExprKind::Spawn(_, args)
        | ExprKind::Template(args)
        | ExprKind::TemplateLit(_, args) => all(args),
        ExprKind::StructLit(_, fields) => all(fields.iter().map(|(_, v, _)| v)),
        ExprKind::Field(e, _)
        | ExprKind::Unary(_, e)
        | ExprKind::Try(e)
        | ExprKind::Measure(e)
        | ExprKind::Assign(_, e)
        | ExprKind::Labelled(_, e)
        | ExprKind::Lambda { body: e, .. } => height(e),
        ExprKind::Apply(e, args) | ExprKind::Method(e, _, args) => height(e).max(all(args)),
        ExprKind::Binary(_, a, b) => height(a).max(height(b)),
        ExprKind::Block(b) => block(b),
        ExprKind::If(c, then, els) => height(c).max(block(then)).max(all(els.as_deref())),
        ExprKind::Match(s, arms) => arms
            .iter()
            .map(|a| height(&a.body).max(all(&a.guard)))
            .fold(height(s), usize::max),
        ExprKind::While(c, contracts, body) => height(c)
            .max(all(contracts.iter().map(|k| &k.expr)))
            .max(block(body)),
        ExprKind::For(_, iter, body) => height(iter).max(block(body)),
        ExprKind::Return(v) | ExprKind::RunCase(v) | ExprKind::CaseRun { value: v, .. } => {
            all(v.as_deref())
        }
        ExprKind::Select {
            arms,
            default,
            cancelled,
        } => arms
            .iter()
            .map(|a| height(&a.chan).max(height(&a.body)))
            .fold(all(default.as_deref()), usize::max)
            .max(all(cancelled.as_deref())),
        ExprKind::School(body, deadline) => height(body).max(all(deadline.as_deref())),
    }
}

/// The [`height`] of the tallest expression in `b`.
fn block_height(b: &Block) -> usize {
    let stmts = b.stmts.iter().map(|s| match s {
        Stmt::Let { value, .. } => value,
        Stmt::Expr(e) => e,
    });
    stmts
        .chain(b.tail.as_deref())
        .map(height)
        .max()
        .unwrap_or(0)
}

/// `body` with the parameters written as patterns matched, first first:
/// `fn f((a, b): (Int, Int)) = a + b` is `fn f(p: (Int, Int)) = match p { (a, b) => a + b }`.
/// Each is a level of the tree, as a link of a chain is.
fn match_params(body: Expr, patterns: Vec<(String, Pattern)>) -> PResult<Expr> {
    if !patterns.is_empty() {
        let tall = height(&body);
        if tall + patterns.len() > MAX_HEIGHT {
            let past = MAX_HEIGHT.saturating_sub(tall);
            return Err(too_tall(patterns[past].1.span));
        }
    }
    Ok(patterns.into_iter().rev().fold(body, |body, (name, pat)| {
        // At the parameter, which an error about the match is about.
        let span = pat.span;
        let arm = Arm {
            pat,
            guard: None,
            body,
            span,
        };
        let scrutinee = Expr {
            kind: ExprKind::Var(name),
            span,
        };
        Expr {
            kind: ExprKind::Match(Box::new(scrutinee), vec![arm]),
            span,
        }
    }))
}

pub fn parse(tokens: Vec<Token>, src: &str) -> PResult<Program> {
    parse_in(tokens, src, "")
}

/// Parses items the compiler wrote for a file (a derived impl), in which
/// `name.` stands for the package at `path` whatever the file's own imports
/// call it.
pub fn parse_written(tokens: Vec<Token>, src: &str, packages: &[(&str, &str)]) -> PResult<Program> {
    let mut p = Parser {
        src,
        tokens,
        pos: 0,
        no_struct: false,
        form_text: false,
        depth: 0,
        in_each: false,
        bodies: Vec::new(),
        packages: packages
            .iter()
            .map(|(name, path)| (name.to_string(), path.to_string()))
            .collect(),
        // Code the compiler writes is its own version's.
        lang: crate::lang_version::CURRENT,
    };
    p.skip_semis();
    let mut items = Vec::new();
    while p.peek() != &Tok::Eof {
        items.extend(p.impl_decl()?);
        p.skip_semis();
    }
    for item in &mut items {
        if let Item::Fn(f) = item
            && let Some(owner) = &mut f.owner
        {
            owner.derived = true;
        }
    }
    Ok(Program {
        experimental: Vec::new(),
        imports: Vec::new(),
        items,
        hides: Vec::new(),
        texts: None,
    })
}

/// Parses a file of a package in the module `module` (empty for the main
/// project). The module's own packages are imported by their directory in
/// it; [`Import::path`] and qualified names use the full path,
/// `module/dir`, so two modules' `util` packages stay apart.
pub fn parse_in(tokens: Vec<Token>, src: &str, module: &str) -> PResult<Program> {
    parse_versioned(tokens, src, module, crate::lang_version::CURRENT)
}

/// [`parse_in`], for a package written for the language version `lang`
/// (SPEC §13.7): syntax gated by version follows it.
pub fn parse_versioned(
    tokens: Vec<Token>,
    src: &str,
    module: &str,
    lang: crate::lang_version::LangVersion,
) -> PResult<Program> {
    let mut p = Parser {
        src,
        tokens,
        pos: 0,
        no_struct: false,
        form_text: false,
        depth: 0,
        in_each: false,
        packages: HashMap::new(),
        lang,
        bodies: Vec::new(),
    };
    p.skip_semis();
    let experimental = p.experimental()?;
    let mut imports = Vec::new();
    while matches!(p.peek(), Tok::Lower(w) if w == "import") {
        let mut import = p.import()?;
        // A module's own packages by their directory; the standard ones are
        // everyone's.
        let file = [crate::js::FILE, crate::styles::FILE]
            .iter()
            .any(|f| import.path.starts_with(f));
        if !module.is_empty()
            && !file
            && !is_remote(&import.path)
            && !import.path.starts_with("std/")
        {
            import.path = format!("{module}/{}", import.path);
        }
        p.packages.insert(import.alias.clone(), import.path.clone());
        imports.push(import);
        p.skip_semis();
    }
    let mut items = Vec::new();
    while p.peek() != &Tok::Eof {
        if matches!(p.peek(), Tok::Lower(w) if w == "impl") {
            items.extend(p.impl_decl()?);
        } else {
            let item = p.item()?;
            let derived = match &item {
                // A derived struct's fields are not known yet (`crate::derived`).
                Item::Struct(s) if s.derivation.is_some() => Vec::new(),
                Item::Struct(s) => {
                    let mut items = crate::derive::for_struct(s, &p.packages, None)?;
                    items.extend(invariant_fn(s));
                    items
                }
                Item::Enum(e) => crate::derive::for_enum(e, &p.packages)?,
                _ => Vec::new(),
            };
            items.push(item);
            items.extend(derived);
        }
        p.skip_semis();
    }
    let texts = p.texts();
    Ok(Program {
        experimental,
        imports,
        items,
        texts: Some(texts),
        hides: Vec::new(),
    })
}

/// For a struct with a `where` clause: the function each value built is
/// passed to, its fields one parameter each, which `requires` them. So they
/// are checked as any `requires` is: proved by the verifier where it can,
/// and at run time where it does not.
fn invariant_fn(s: &StructDecl) -> Option<Item> {
    if s.invariants.is_empty() {
        return None;
    }
    let params = s
        .fields
        .iter()
        .map(|f| Param {
            name: f.name.clone(),
            ty: f.ty.clone(),
            span: f.span,
            labelled: false,
            given: false,
        })
        .collect();
    let contracts = s
        .invariants
        .iter()
        .map(|c| Contract {
            kind: ContractKind::Requires,
            ..c.clone()
        })
        .collect();
    Some(Item::Fn(FnDecl {
        name: crate::ast::invariant_fn(&s.name),
        generics: s.generics.clone(),
        bounds: s.generics.iter().map(|_| Vec::new()).collect(),
        owner: None,
        effect_params: Vec::new(),
        public: false,
        params,
        ret: None,
        effects: Vec::new(),
        contracts,
        test: None,
        cases: Vec::new(),
        case_of: None,
        prelude: false,
        attrs: Vec::new(),
        package: String::new(),
        body: Expr {
            kind: ExprKind::Unit,
            span: s.span,
        },
        span: s.span,
    }))
}

/// The attributes there are (SPEC §4, attributes).
const ATTRIBUTES: [&str; 9] = [
    "allow", "arg", "column", "database", "health", "json", "route", "table", "xml",
];

/// Where attributes stand, for checking that they may.
enum Place<'a> {
    Function,
    /// A type, or a field or constructor of one: the type's name, and
    /// what of its derives an attribute is read by.
    Type(&'a str, Reads),
    Elsewhere,
}

/// Which derives of a type read attributes: `@json` is read by `derives
/// Json` (or `ToJson`, `FromJson`), `@xml` by `derives Xml` (or `ToXml`,
/// `FromXml`), `@column` by `derives Table` and `derives Row`.
#[derive(Clone, Copy)]
struct Reads {
    json: bool,
    xml: bool,
    columns: bool,
}

impl Reads {
    fn of(derives: &[(String, Span)]) -> Reads {
        let any = |names: &[&str]| derives.iter().any(|(d, _)| names.contains(&d.as_str()));
        Reads {
            json: any(&crate::derive::JSON_DERIVES),
            xml: any(&crate::derive::XML_DERIVES),
            columns: any(&["Table", "Row"]),
        }
    }
}

fn check_places(attrs: &[Attribute], place: Place) -> PResult<()> {
    for a in attrs {
        match (a.name.as_str(), &place) {
            ("allow" | "health", Place::Function) => {}
            ("json", Place::Type(_, r)) if r.json => {}
            ("xml", Place::Type(_, r)) if r.xml => {}
            ("column", Place::Type(_, r)) if r.columns => {}
            // What it says, and whether the type derives `Args`, `derives
            // Args` checks (`src/derive.rs`).
            ("arg", Place::Type(..)) => {}
            // And `derives Route`, `@route`.
            ("route", Place::Type(..)) => {}
            // And `derives Table`, `@table`.
            ("table", Place::Type(..)) => {}
            // And `derives Database`, `@database`.
            ("database", Place::Type(..)) => {}
            (n, Place::Type(..)) if n == LINEAR_ATTR || n == OPAQUE_ATTR || n == NEWTYPE_ATTR => {}
            ("allow", _) => {
                return Err(CompileError::new(a.span, "`@allow` goes before a function"));
            }
            ("health", _) => {
                return Err(CompileError::new(
                    a.span,
                    "`@health` goes before a function",
                ));
            }
            ("arg", _) => {
                return Err(CompileError::new(
                    a.span,
                    "`@arg` goes before a field of a type that derives Args",
                ));
            }
            ("route", _) => {
                return Err(CompileError::new(
                    a.span,
                    "`@route` goes before a constructor of an enum that derives Route",
                ));
            }
            ("database", _) => {
                return Err(CompileError::new(
                    a.span,
                    "`@database` goes before a struct that derives Database",
                ));
            }
            ("table", _) => {
                return Err(CompileError::new(
                    a.span,
                    "`@table` goes before a struct that derives Table",
                ));
            }
            ("column", Place::Type(name, _)) => {
                return Err(CompileError::new(
                    a.span,
                    format!(
                        "`@column` is read by `derives Table` and `derives Row`, which '{name}' does not have"
                    ),
                ));
            }
            ("column", _) => {
                return Err(CompileError::new(
                    a.span,
                    "`@column` goes before a field of a struct that derives Table or Row",
                ));
            }
            ("json", Place::Type(name, _)) => {
                return Err(CompileError::new(
                    a.span,
                    format!("`@json` is read by `derives Json`, which '{name}' does not have"),
                ));
            }
            ("xml", Place::Type(name, _)) => {
                return Err(CompileError::new(
                    a.span,
                    format!("`@xml` is read by `derives Xml`, which '{name}' does not have"),
                ));
            }
            ("xml", _) => {
                return Err(CompileError::new(
                    a.span,
                    "`@xml` goes before a type that derives Xml, or one of its fields or constructors",
                ));
            }
            _ => {
                return Err(CompileError::new(
                    a.span,
                    "`@json` goes before a type that derives Json, or one of its fields or constructors",
                ));
            }
        }
    }
    Ok(())
}

/// Whether an import path names a package on another host (`github.com/...`)
/// rather than a directory of the project: its first segment has a dot.
pub fn is_remote(path: &str) -> bool {
    path.split('/').next().is_some_and(|s| s.contains('.'))
}

/// The hint at an assignment in a condition: `if x = 5`.
const COMPARE: &str = "; to compare, write `{name} == ...`";

struct Parser<'s> {
    src: &'s str,
    tokens: Vec<Token>,
    pos: usize,
    /// Set while parsing `if`/`while` conditions and `match` scrutinees, where
    /// `Name {` must start the body, not a struct literal (same rule as Rust).
    no_struct: bool,
    /// Inside a `<textarea>` or an `<option>`, whose text a form sends.
    form_text: bool,
    /// How many productions that nest are open: at most [`MAX_NESTING`].
    depth: usize,
    /// Imported packages: the name the file uses -> the import path. Names
    /// from a package are written `name.item` and kept as `path.item`.
    packages: HashMap<String, String>,
    /// The language version of the package being parsed (SPEC §13.7). No
    /// syntax is gated by version yet; the first such change reads it, as
    /// `self.lang.has(&lang_version::SOME_CHANGE)`.
    #[allow(dead_code)]
    lang: crate::lang_version::LangVersion,
    /// Set while parsing a test's `each case`, where `run case` is written.
    in_each: bool,
    /// The bodies of the functions that are checked once each, as they are
    /// written (not generic, not in a generic `impl` or a trait): the
    /// function's place and name, and its body's tokens, from one index to
    /// before another. See [`FnBody`].
    bodies: Vec<(Span, String, usize, usize)>,
}

impl Parser<'_> {
    /// The file's tokens as two kinds of text, hashed: each body of
    /// [`Parser::bodies`] by itself, and all the rest together, with a mark
    /// where a body was. Comments and blank space are in neither.
    fn texts(&self) -> Texts {
        use std::hash::Hasher;
        let token = |h: &mut std::collections::hash_map::DefaultHasher, t: &Token| {
            h.write_usize(t.end - t.start);
            h.write(&self.src.as_bytes()[t.start..t.end]);
        };
        let mut rest = std::collections::hash_map::DefaultHasher::new();
        let mut bodies = Vec::with_capacity(self.bodies.len());
        let mut at = 0;
        for (nth, (span, name, from, to)) in self.bodies.iter().enumerate() {
            for t in &self.tokens[at..*from] {
                token(&mut rest, t);
            }
            rest.write_usize(usize::MAX);
            let mut body = std::collections::hash_map::DefaultHasher::new();
            body.write_usize(nth);
            body.write(name.as_bytes());
            for t in &self.tokens[*from..*to] {
                token(&mut body, t);
            }
            bodies.push(FnBody {
                span: *span,
                name: name.clone(),
                key: body.finish(),
            });
            at = *to;
        }
        for t in &self.tokens[at..] {
            token(&mut rest, t);
        }
        Texts {
            rest: rest.finish(),
            bodies,
        }
    }

    fn peek(&self) -> &Tok {
        &self.tokens[self.pos].tok
    }

    fn peek_at(&self, n: usize) -> &Tok {
        &self.tokens[(self.pos + n).min(self.tokens.len() - 1)].tok
    }

    /// At `same as`, which starts a function's `same as f` clause.
    fn at_same_as(&self) -> bool {
        matches!(self.peek(), Tok::Lower(w) if w == "same")
            && matches!(self.peek_at(1), Tok::Lower(w) if w == "as")
    }

    /// `same as` or `cost` after any statement terminators at the current
    /// position: a clause on a line of its own.
    fn same_as_past_semis(&self) -> bool {
        let mut i = self.pos;
        while self.tokens[i].tok == Tok::Semi {
            i += 1;
        }
        let word = |i: usize, w: &str| matches!(&self.tokens[i.min(self.tokens.len() - 1)].tok, Tok::Lower(x) if x == w);
        word(i, "same") && word(i + 1, "as") || self.at_cost(i)
    }

    /// At `cost` followed by a growth (`n`, `1`, `log(n)`): a `cost` clause,
    /// not a variable of the name.
    fn at_cost(&self, i: usize) -> bool {
        let tok = |i: usize| &self.tokens[i.min(self.tokens.len() - 1)].tok;
        matches!(tok(i), Tok::Lower(w) if w == "cost")
            && matches!(tok(i + 1), Tok::Lower(_) | Tok::Int(_))
    }

    /// `cost growth [where n = size, ...]`: how the work of a call grows
    /// with the sizes of its input. The expression is a block of the sizes
    /// as `let`s, then the growth: `{ let n = xs.len(); n * log(n) }`.
    fn cost(&mut self) -> PResult<Contract> {
        let span = self.bump().span;
        let start = self.tokens[self.pos].start;
        let saved = std::mem::replace(&mut self.no_struct, true);
        let growth = self.nested(Self::pipe);
        self.no_struct = saved;
        let growth = growth?;
        let mut stmts = Vec::new();
        if self.peek() == &Tok::Where {
            self.bump();
            loop {
                let (name, at) = self.binding("the name of a size")?;
                self.expect(Tok::Assign, "'='")?;
                let saved = std::mem::replace(&mut self.no_struct, true);
                let value = self.nested(Self::pipe);
                self.no_struct = saved;
                stmts.push(Stmt::Let {
                    name,
                    mutable: false,
                    ty: None,
                    value: value?,
                    span: at,
                });
                if !self.eat(&Tok::Comma) {
                    break;
                }
            }
        }
        let end = self.tokens[self.pos - 1].end;
        let at = growth.span;
        Ok(Contract {
            kind: ContractKind::Cost,
            expr: Expr {
                kind: ExprKind::Block(Block {
                    stmts,
                    tail: Some(Box::new(growth)),
                    span: at,
                }),
                span: at,
            },
            text: self.src[start..end].to_string(),
            span,
            visible_params: None,
        })
    }

    /// The first token after any statement terminators at the current position.
    fn peek_past_semis(&self) -> &Tok {
        let mut i = self.pos;
        while self.tokens[i].tok == Tok::Semi {
            i += 1;
        }
        &self.tokens[i].tok
    }

    fn span(&self) -> Span {
        self.tokens[self.pos].span
    }

    /// Consumes the current token and returns it. The parser never goes
    /// back, so the token's payload is moved out rather than copied; its span
    /// and byte range stay for later look-ups.
    fn bump(&mut self) -> Token {
        let t = &mut self.tokens[self.pos];
        if t.tok == Tok::Eof {
            return t.clone();
        }
        self.pos += 1;
        Token {
            tok: std::mem::replace(&mut t.tok, Tok::Semi),
            span: t.span,
            start: t.start,
            end: t.end,
        }
    }

    fn eat(&mut self, tok: &Tok) -> bool {
        if self.peek() == tok {
            self.bump();
            true
        } else {
            false
        }
    }

    fn expect(&mut self, tok: Tok, what: &str) -> PResult<Span> {
        if self.peek() == &tok {
            Ok(self.bump().span)
        } else {
            Err(self.unexpected(what))
        }
    }

    fn skip_semis(&mut self) {
        while self.peek() == &Tok::Semi {
            self.bump();
        }
    }

    /// Skips separators (newlines, `;` and `,`) between list elements in braces.
    /// Line ends and `,` between the elements of a list in `{ }`: any
    /// number, but never `,,`.
    fn skip_separators(&mut self) -> PResult<()> {
        while matches!(self.peek(), Tok::Semi | Tok::Comma) {
            if self.bump().tok == Tok::Comma {
                self.no_double_comma()?;
            }
        }
        Ok(())
    }

    /// After an element of a list in `( )` or `[ ]`: whether another may
    /// follow. A `,`, a line end or both separate two elements, the list may
    /// end after one, and `,,` is an error. A `;` written out is none.
    fn more(&mut self, close: &Tok) -> PResult<bool> {
        let mut separated = false;
        while self.peek() == &Tok::Semi && self.tokens[self.pos].start == self.tokens[self.pos].end
        {
            self.bump();
            separated = true;
        }
        if self.eat(&Tok::Comma) {
            separated = true;
            self.no_double_comma()?;
        }
        Ok(separated && self.peek() != close)
    }

    fn no_double_comma(&self) -> PResult<()> {
        if self.peek() == &Tok::Comma {
            return Err(CompileError::new(
                self.span(),
                "`,,` leaves an element out: one `,` goes between two elements",
            ));
        }
        Ok(())
    }

    /// Whether nothing stands between the current token and the one before.
    fn touching(&self) -> bool {
        self.pos > 0 && self.tokens[self.pos - 1].end == self.tokens[self.pos].start
    }

    /// At the `[` of `xs[i]`: it touches the end of a value. `xs [i]` is two
    /// expressions.
    fn at_index(&self) -> bool {
        if self.peek() != &Tok::LBracket || !self.touching() {
            return false;
        }
        let prev = &self.tokens[self.pos - 1];
        self.src[prev.start..prev.end].ends_with(|c: char| {
            c.is_ascii_lowercase() || c.is_ascii_digit() || matches!(c, '_' | ')' | ']' | '?' | '"')
        }) && !self.src[prev.start..prev.end].starts_with(|c: char| c.is_ascii_uppercase())
    }

    fn unexpected(&self, what: &str) -> CompileError {
        let found = match self.peek() {
            // As written: `1e5`, not `100000.0`.
            Tok::Float(_) => {
                let t = &self.tokens[self.pos];
                format!("float {}", &self.src[t.start..t.end])
            }
            tok => describe(tok),
        };
        let hint = self.hint(what);
        CompileError::new(self.span(), format!("expected {what}, found {found}{hint}"))
    }

    /// What was likely meant, for a mistake that other languages make
    /// natural: `if p.x = 2`, `0xff`, a header's clauses out of order, a
    /// struct literal in the head of an `if`.
    fn hint(&self, what: &str) -> String {
        // Tokens already read gave their payloads away (`bump`): what they
        // were is read from the source.
        let text = |back: usize| {
            self.pos
                .checked_sub(back)
                .map(|i| &self.tokens[i])
                .map_or("", |t| &self.src[t.start..t.end])
        };
        let cur = &self.tokens[self.pos];
        let touching = self.touching();
        let name = |t: &str| t.starts_with(|c: char| c.is_ascii_lowercase() || c == '_');
        let upper = |t: &str| t.starts_with(|c: char| c.is_ascii_uppercase());
        let prev = text(1);
        match &cur.tok {
            Tok::Assign if name(prev) && text(2) == "." => {
                "; an assignment is a statement, not a value: it goes on a line of a block or after an arm's `=>`; to compare, write `==`".to_string()
            }
            Tok::AssignOp(_) if name(prev) && text(2) == "." => {
                "; an assignment is a statement, not a value: it goes on a line of a block or after an arm's `=>`".to_string()
            }
            Tok::Lower(w) if touching && prev == "0" && w.starts_with(['x', 'b', 'o']) => {
                "; Ayu has no hexadecimal, binary or octal literals yet: write the number in decimal".to_string()
            }
            Tok::With if what == "'{'" => {
                "; `with` comes before `requires` and `ensures`".to_string()
            }
            Tok::Colon if name(prev) && text(2) == "{" && upper(text(3)) => {
                "; a struct literal in the head of an `if`, `while`, `for` or `match` goes in parentheses: `(P { x: 1 })`".to_string()
            }
            _ => String::new(),
        }
    }

    /// Parses with `f` one level deeper, or refuses past [`MAX_NESTING`].
    fn nested<T>(&mut self, f: impl FnOnce(&mut Self) -> PResult<T>) -> PResult<T> {
        if self.depth == MAX_NESTING {
            return Err(too_deep(self.span()));
        }
        self.depth += 1;
        let result = f(self);
        self.depth -= 1;
        result
    }

    /// One more link at `at` of a chain whose value so far is `last`, with
    /// `parts` beside it: the chain's height, which `tall` keeps (measured
    /// at the first link), grows by one, past [`MAX_HEIGHT`] an error.
    fn link<'a>(
        tall: &mut Option<usize>,
        last: &Expr,
        parts: impl IntoIterator<Item = &'a Expr>,
        at: Span,
    ) -> PResult<()> {
        let below = tall.unwrap_or_else(|| height(last));
        let h = parts.into_iter().map(height).fold(below, usize::max) + 1;
        if h > MAX_HEIGHT {
            return Err(too_tall(at));
        }
        *tall = Some(h);
        Ok(())
    }

    fn lower(&mut self, what: &str) -> PResult<(String, Span)> {
        match self.peek().clone() {
            Tok::Lower(name) if RESERVED.contains(&name.as_str()) => Err(CompileError::new(
                self.span(),
                format!(
                    "expected {what}, found '{name}', a reserved word: it starts an item (SPEC §3)"
                ),
            )),
            // (One of JavaScript's names, where it is Ayu's to give.)
            Tok::Lower(name) if let Some(message) = lexer::mixed_case(&name) => {
                Err(CompileError::new(self.span(), message))
            }
            Tok::Lower(name) => Ok((name, self.bump().span)),
            // The case is the kind of name (SPEC §3).
            Tok::Upper(name) => {
                let mut e = self.unexpected(what);
                e.message += &format!(
                    "; this name starts with a lower-case letter, and is written in snake_case: `{}`",
                    snake_case(&name)
                );
                Err(e)
            }
            _ => Err(self.unexpected(what)),
        }
    }

    /// A name for a new variable, which may not hide an imported package.
    fn binding(&mut self, what: &str) -> PResult<(String, Span)> {
        let (name, span) = self.lower(what)?;
        if self.packages.contains_key(&name) {
            return Err(CompileError::new(
                span,
                format!("'{name}' is an imported package; choose another name"),
            ));
        }
        Ok((name, span))
    }

    /// At `name.` where `name` is an imported package: consumes both and
    /// returns the package's import path.
    fn package_prefix(&mut self) -> Option<String> {
        let Tok::Lower(name) = self.peek() else {
            return None;
        };
        let path = self.packages.get(name)?.clone();
        if self.peek_at(1) != &Tok::Dot {
            return None;
        }
        self.bump();
        self.bump();
        Some(path)
    }

    /// Whether a `let` binds a constructor's fields after it: `let Wrap(x) = w`.
    fn at_let_ctor(&self) -> bool {
        match self.peek_at(1) {
            Tok::Upper(_) => true,
            Tok::Lower(name) => self.packages.contains_key(name) && self.peek_at(2) == &Tok::Dot,
            _ => false,
        }
    }

    /// Whether a parameter starts here with a pattern, not a name:
    /// `(a, b)`, `_`, `Some(x)` or `pkg.Wrap(x)`.
    fn at_param_pattern(&self) -> bool {
        match self.peek() {
            Tok::LParen | Tok::Underscore | Tok::Upper(_) => true,
            Tok::Lower(name) => self.packages.contains_key(name) && self.peek_at(1) == &Tok::Dot,
            _ => false,
        }
    }

    /// A parameter written as a pattern: it gets a name no program can
    /// write (the `n`th parameter's), and the body matches it.
    fn param_pattern(
        &mut self,
        n: usize,
        patterns: &mut Vec<(String, Pattern)>,
    ) -> PResult<(String, Span)> {
        let span = self.span();
        let pat = self.pattern()?;
        let name = format!("{PARAM_PREFIX}{n}");
        patterns.push((name.clone(), pat));
        Ok((name, span))
    }

    /// `import "path"` or `import "path" as name`.
    fn import(&mut self) -> PResult<Import> {
        let span = self.bump().span;
        let Tok::Str(path) = self.peek().clone() else {
            return Err(self.unexpected("a package path in quotes, as in `import \"util/text\"`"));
        };
        self.bump();
        if crate::js::is_file(&path) {
            return self.js_import(&path, span);
        }
        if path.ends_with(".css") {
            return self.css_import(&path, span);
        }
        let bad = path.is_empty()
            || path.starts_with('/')
            || path
                .split('/')
                .any(|s| s.is_empty() || s == "." || s == ".." || s.contains('\\'));
        if bad {
            return Err(CompileError::new(
                span,
                format!(
                    "{path:?} is not a package path: use the package's directory, relative to the project, as in \"util/text\""
                ),
            ));
        }
        let alias = if matches!(self.peek(), Tok::Lower(w) if w == "as") {
            self.bump();
            self.lower("a name for the package")?.0
        } else {
            let last = path.rsplit('/').next().unwrap_or(&path);
            let ok = last.starts_with(|c: char| c.is_ascii_lowercase())
                && last
                    .chars()
                    .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '_');
            if !ok {
                return Err(CompileError::new(
                    span,
                    format!(
                        "'{last}' cannot be used as a name; give the package one with `as`, as in `import {path:?} as name`"
                    ),
                ));
            }
            last.to_string()
        };
        if let Some(other) = self.packages.get(&alias) {
            return Err(CompileError::new(
                span,
                format!(
                    "'{alias}' already names the package {other:?}; give one of them another name with `as`"
                ),
            ));
        }
        Ok(Import { path, alias, span })
    }

    /// `import "./vendor/leaflet.css"`, after the path: a style sheet, from
    /// the directory of this one, which has no name here.
    fn css_import(&mut self, path: &str, span: Span) -> PResult<Import> {
        if path.starts_with('/') || path.contains(['\\', ':', '?', '#']) || path.contains("//") {
            return Err(CompileError::new(
                span,
                format!(
                    "{path:?} is not a file of the project: a style sheet is imported by its path from this one, as in \"./vendor/leaflet.css\""
                ),
            ));
        }
        if matches!(self.peek(), Tok::Lower(w) if w == "as") {
            return Err(CompileError::new(
                self.span(),
                "a style sheet has no name in the program: it holds for the whole page",
            ));
        }
        let path = format!("{}{path}", crate::styles::FILE);
        let alias = String::new();
        Ok(Import { path, alias, span })
    }

    /// `import "./vendor/chart.js"`, after the path: a JavaScript file,
    /// from the directory of this one.
    fn js_import(&mut self, path: &str, span: Span) -> PResult<Import> {
        if path.starts_with('/') || path.contains(['\\', ':', '?', '#']) || path.contains("//") {
            return Err(CompileError::new(
                span,
                format!(
                    "{path:?} is not a file of the project: a JavaScript file is imported by its path from this one, as in \"./vendor/chart.js\""
                ),
            ));
        }
        let alias = if matches!(self.peek(), Tok::Lower(w) if w == "as") {
            self.bump();
            self.lower("a name for the file")?.0
        } else {
            let file = path.rsplit('/').next().unwrap_or(path);
            let stem = file.rsplit_once('.').map_or(file, |f| f.0);
            let ok = stem.starts_with(|c: char| c.is_ascii_lowercase())
                && stem
                    .chars()
                    .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '_');
            if !ok {
                return Err(CompileError::new(
                    span,
                    format!(
                        "'{stem}' cannot be used as a name; give the file one with `as`, as in `import {path:?} as name`"
                    ),
                ));
            }
            stem.to_string()
        };
        if let Some(other) = self.packages.get(&alias) {
            let other = other.strip_prefix(crate::js::FILE).unwrap_or(other);
            return Err(CompileError::new(
                span,
                format!(
                    "'{alias}' already names {other:?}; give one of them another name with `as`"
                ),
            ));
        }
        let path = format!("{}{path}", crate::js::FILE);
        Ok(Import { path, alias, span })
    }

    /// Whether the file has JavaScript's values: it imports `std/js` or a
    /// JavaScript file.
    fn has_js(&self) -> bool {
        self.packages
            .values()
            .any(|p| p == crate::js::PACKAGE || p.starts_with(crate::js::FILE))
    }

    /// The name at the token `n` from here, as JavaScript has it: any word,
    /// Ayu's own too (`type`, `for`).
    fn js_name_at(&self, n: usize) -> Option<&str> {
        let t = self.tokens.get(self.pos + n)?;
        let text = self.src.get(t.start..t.end)?;
        let word = |c: char| c.is_alphanumeric() || c == '_' || c == '$';
        (text.starts_with(|c: char| word(c) && !c.is_ascii_digit()) && text.chars().all(word))
            .then_some(text)
    }

    /// Whether `{ name: ...` starts here: an object for JavaScript.
    fn at_js_object(&self) -> bool {
        if self.peek() != &Tok::LBrace {
            return false;
        }
        let mut n = 1;
        while self.peek_at(n) == &Tok::Semi {
            n += 1;
        }
        self.peek_at(n + 1) == &Tok::Colon
            && (matches!(self.peek_at(n), Tok::Str(_)) || self.js_name_at(n).is_some())
    }

    /// `{ type: "bar", data: { ... } }`: an object for JavaScript, a
    /// `js.Arg`.
    fn js_object(&mut self) -> PResult<ExprKind> {
        let span = self.span();
        if !self.has_js() {
            return Err(CompileError::new(
                span,
                "`{ name: value }` is an object for JavaScript, which needs `import \"std/js\"`; a struct's value starts with its name, `Point { x: 1 }`",
            ));
        }
        self.bump();
        let saved = std::mem::replace(&mut self.no_struct, false);
        let mut fields: Vec<Expr> = Vec::new();
        let mut names: Vec<String> = Vec::new();
        self.skip_separators()?;
        while self.peek() != &Tok::RBrace {
            let at = self.span();
            let name = match self.peek().clone() {
                Tok::Str(s) => s,
                _ => match self.js_name_at(0) {
                    Some(n) => n.to_string(),
                    None => return Err(self.unexpected("a name or '}'")),
                },
            };
            if names.contains(&name) {
                return Err(CompileError::new(at, format!("'{name}' is given twice")));
            }
            let short = matches!(self.peek(), Tok::Lower(_));
            self.bump();
            let value = if self.eat(&Tok::Colon) {
                self.expr()?
            } else if short {
                // `{ data, options }`, as JavaScript has it.
                Expr {
                    kind: ExprKind::Var(name.clone()),
                    span: at,
                }
            } else {
                return Err(self.unexpected("':'"));
            };
            names.push(name.clone());
            let name = Expr {
                kind: ExprKind::Str(name),
                span: at,
            };
            fields.push(Expr {
                kind: ExprKind::Ctor(tuple_name(2, at)?, vec![name, crate::js::given(value)]),
                span: at,
            });
            if !matches!(self.peek(), Tok::Semi | Tok::Comma | Tok::RBrace) {
                return Err(self.unexpected("',' or '}'"));
            }
            self.skip_separators()?;
        }
        self.bump();
        self.no_struct = saved;
        let list = Expr {
            kind: ExprKind::List(fields),
            span,
        };
        Ok(ExprKind::Call(crate::js::OBJECT.into(), vec![list]))
    }

    /// The JavaScript file that `name` is imported as, as a value.
    fn js_module(&self, name: &str, span: Span) -> Option<ExprKind> {
        let path = self.packages.get(name)?.strip_prefix(crate::js::FILE)?;
        let path = Expr {
            kind: ExprKind::Str(path.to_string()),
            span,
        };
        Some(ExprKind::Call(crate::js::MODULE.into(), vec![path]))
    }

    fn upper(&mut self, what: &str) -> PResult<(String, Span)> {
        match self.peek().clone() {
            Tok::Upper(name) => Ok((name, self.bump().span)),
            // The case is the kind of name (SPEC §3).
            Tok::Lower(name) => {
                let mut e = self.unexpected(what);
                e.message += &format!(
                    "; this name starts with an upper-case letter, and is written in UpperCamelCase: `{}`",
                    upper_camel_case(&name)
                );
                Err(e)
            }
            _ => Err(self.unexpected(what)),
        }
    }

    fn ty(&mut self) -> PResult<TypeExpr> {
        self.nested(Self::type_expr)
    }

    fn type_expr(&mut self) -> PResult<TypeExpr> {
        let span = self.span();
        if self.eat(&Tok::LParen) {
            if self.eat(&Tok::RParen) {
                return Ok(TypeExpr::Unit(span));
            }
            // `(T)`: parentheses only group, as in `-> (fn() -> Int) with Stdio`;
            // `(A, B)` is a tuple.
            let mut items = vec![self.ty()?];
            while self.more(&Tok::RParen)? {
                items.push(self.ty()?);
            }
            self.expect(Tok::RParen, "')'")?;
            if items.len() == 1 {
                return Ok(items.pop().expect("one type"));
            }
            let name = tuple_name(items.len(), span)?;
            return Ok(TypeExpr::Named(name, items, span));
        }
        if self.eat(&Tok::Fn) {
            self.expect(Tok::LParen, "'('")?;
            let mut params = Vec::new();
            while self.peek() != &Tok::RParen {
                params.push(self.ty()?);
                if !self.more(&Tok::RParen)? {
                    break;
                }
            }
            self.expect(Tok::RParen, "')'")?;
            let ret = if self.eat(&Tok::Arrow) {
                Some(Box::new(self.ty()?))
            } else {
                None
            };
            // `with A, B`: a comma continues the list only before another
            // capability name, so `f: fn() with Stdio, x: Int` still parses
            // (a capability variable is not followed by `:`).
            let mut effects = Vec::new();
            if self.eat(&Tok::With) {
                loop {
                    effects.push(self.capability()?);
                    if self.peek() == &Tok::Comma
                        && (matches!(self.peek_at(1), Tok::Upper(_))
                            || matches!(self.peek_at(1), Tok::Lower(_))
                                && self.peek_at(2) != &Tok::Colon)
                    {
                        self.bump();
                    } else {
                        break;
                    }
                }
            }
            return Ok(TypeExpr::Fn {
                params,
                ret,
                effects,
                span,
            });
        }
        let package = self.package_prefix();
        let (mut name, span) = self.upper("a type name")?;
        if let Some(path) = package {
            // `chart.Chart`, of a JavaScript file: a value of JavaScript's,
            // that its type definitions tell more of (`crate::dts`).
            if path.starts_with(crate::js::FILE) {
                let of = TypeExpr::Named(format!("{path}#{name}"), Vec::new(), span);
                return Ok(TypeExpr::Named(crate::js::VALUE.into(), vec![of], span));
            }
            name = format!("{path}.{name}");
        }
        let mut args = Vec::new();
        if self.eat(&Tok::LBracket) {
            loop {
                // A capability variable, as what a struct's is (`Routes[e]`);
                // `pkg.Type` is a type.
                if let Tok::Lower(v) = self.peek().clone()
                    && self.peek_at(1) != &Tok::Dot
                {
                    let span = self.bump().span;
                    args.push(TypeExpr::Named(v, Vec::new(), span));
                } else {
                    args.push(self.ty()?);
                }
                if !self.more(&Tok::RBracket)? {
                    break;
                }
            }
            self.expect(Tok::RBracket, "']'")?;
        }
        Ok(TypeExpr::Named(name, args, span))
    }

    /// Optional type parameter list: `[A, B]`.
    /// A capability (`Stdio`) or a capability variable (`e`).
    fn capability(&mut self) -> PResult<(String, Span)> {
        let start = self.span();
        if let Some(path) = self.package_prefix() {
            let (name, _) = self.upper("a capability name")?;
            return Ok((format!("{path}.{name}"), start));
        }
        if let Tok::Lower(name) = self.peek().clone() {
            let span = self.bump().span;
            return Ok((name, span));
        }
        let (name, span) = self.upper("a capability name such as Stdio")?;
        // `Log[Warn]`: a capability with its argument, which the type
        // checker reads (only `Log` takes one, a level).
        if self.peek() == &Tok::LBracket {
            self.bump();
            let (arg, _) = self.upper("a level such as Warn")?;
            self.expect(Tok::RBracket, "']'")?;
            return Ok((format!("{name}[{arg}]"), span));
        }
        Ok((name, span))
    }

    /// `[T: Show + Eq, U, e]`: type parameters with the traits they must
    /// implement, then capability variables (lower-case).
    fn fn_generics(&mut self) -> PResult<(Vec<String>, Bounds, Vec<String>)> {
        let mut types = Vec::new();
        let mut bounds = Vec::new();
        let mut effects: Vec<String> = Vec::new();
        if self.eat(&Tok::LBracket) {
            loop {
                let span = self.span();
                let (name, list) = match self.peek().clone() {
                    Tok::Lower(n) => {
                        self.bump();
                        (n, &mut effects)
                    }
                    _ => {
                        let (n, _) = self.upper("a type parameter or capability variable")?;
                        let mut traits = Vec::new();
                        if self.eat(&Tok::Colon) {
                            loop {
                                traits.push(self.trait_ref()?);
                                if !self.eat(&Tok::Plus) {
                                    break;
                                }
                            }
                        }
                        bounds.push(traits);
                        (n, &mut types)
                    }
                };
                if list.contains(&name) {
                    return Err(CompileError::new(
                        span,
                        format!("duplicate parameter '{name}'"),
                    ));
                }
                list.push(name);
                if !self.more(&Tok::RBracket)? {
                    break;
                }
            }
            self.expect(Tok::RBracket, "']'")?;
        }
        if effects.len() > crate::effects::MAX_VARS {
            return Err(CompileError::new(
                self.span(),
                format!(
                    "a function may have at most {} capability variables",
                    crate::effects::MAX_VARS
                ),
            ));
        }
        Ok((types, bounds, effects))
    }

    /// A trait with its type arguments: `Show`, `pkg.Show` from an imported
    /// package, `Hole[Part]`.
    fn trait_ref(&mut self) -> PResult<TraitRef> {
        let package = self.package_prefix();
        let (name, span) = self.upper("a trait name")?;
        let name = match package {
            Some(path) => format!("{path}.{name}"),
            None => name,
        };
        let mut args = Vec::new();
        if self.eat(&Tok::LBracket) {
            loop {
                args.push(self.ty()?);
                if !self.more(&Tok::RBracket)? {
                    break;
                }
            }
            self.expect(Tok::RBracket, "']'")?;
        }
        Ok(TraitRef { name, args, span })
    }

    /// `impl[T: Show] Show for Box[T] { fn ... }` or `impl Point { fn ... }`:
    /// each method becomes a function of its own (see [`Owner`]).
    fn impl_decl(&mut self) -> PResult<Vec<Item>> {
        let impl_span = self.bump().span;
        // Capability variables are those of a struct's (`impl[e] Routes[e]`),
        // and each method's first ones.
        let (generics, bounds, effects) = self.fn_generics()?;
        let first = self.ty()?;
        let (trait_ref, self_ty) = if self.eat(&Tok::For) {
            match first {
                TypeExpr::Named(name, args, span) => {
                    (Some(TraitRef { name, args, span }), self.ty()?)
                }
                other => {
                    return Err(CompileError::new(
                        other.span(),
                        "expected a trait name before `for`",
                    ));
                }
            }
        } else {
            (None, first)
        };
        let type_name = match &self_ty {
            TypeExpr::Named(name, _, _) => name.clone(),
            TypeExpr::Unit(_) => "()".to_string(),
            other => {
                return Err(CompileError::new(
                    other.span(),
                    "methods can be defined for named types and () only",
                ));
            }
        };
        self.expect(Tok::LBrace, "'{'")?;
        let mut methods = vec![Item::Impl(ImplDecl {
            generics: generics.clone(),
            effect_params: effects.clone(),
            bounds: bounds.clone(),
            trait_ref: trait_ref.clone(),
            self_ty: self_ty.clone(),
            package: String::new(),
            span: impl_span,
        })];
        self.skip_separators()?;
        while self.peek() != &Tok::RBrace {
            let attrs = self.attributes()?;
            check_places(&attrs, Place::Function)?;
            let written = self.bodies.len();
            let mut f = self.fn_decl_in(Some(&self_ty), false, None)?;
            if !generics.is_empty() {
                // Checked for each use, as a generic function is.
                self.bodies.truncate(written);
            }
            f.attrs = attrs;
            let has_self = f.params.first().is_some_and(|p| p.name == "self");
            f.owner = Some(Owner {
                self_ty: self_ty.clone(),
                trait_name: trait_ref.as_ref().map(|t| (t.name.clone(), t.span)),
                method: f.name.clone(),
                has_self,
                required: false,
                impl_span,
                public: f.public && trait_ref.is_none(),
                derived: false,
            });
            f.name = format!("{type_name}.{}", f.name);
            f.generics.splice(0..0, generics.iter().cloned());
            f.bounds.splice(0..0, bounds.iter().cloned());
            f.effect_params.splice(0..0, effects.iter().cloned());
            // A method's `pub` is on its owner: `public` on a function means
            // more (a module export, its name in the package's table).
            f.public = false;
            methods.push(Item::Fn(f));
            self.skip_separators()?;
        }
        self.bump();
        Ok(methods)
    }

    /// The first line of the doc comment right above the token at `pos`.
    fn doc_line(&self, pos: usize) -> String {
        let from = pos.checked_sub(1).map_or(0, |p| self.tokens[p].end);
        let mut lines = self.src[from..self.tokens[pos].start].rsplit('\n');
        // (What is before the token on its own line.)
        lines.next();
        let first = lines
            .map_while(|l| l.trim().strip_prefix("///"))
            .last()
            .unwrap_or("");
        first.trim().to_string()
    }

    /// `trait Show { fn to_string(self) -> String }`. A method's body, if it
    /// has one, is its default.
    /// Its first token (`pub` or `trait`) is at `first`.
    fn trait_decl(&mut self, first: usize) -> PResult<TraitDecl> {
        let about = self.doc_line(first);
        let span = self.bump().span;
        let (name, name_span) = self.upper("a trait name")?;
        let generics = self.generics()?;
        let self_ty = TypeExpr::Named("Self".to_string(), Vec::new(), name_span);
        // What each method's `Self` is bounded by: this trait, with its own
        // type parameters as the arguments.
        let bound = TraitRef {
            name: name.clone(),
            args: generics
                .iter()
                .map(|g| TypeExpr::Named(g.clone(), Vec::new(), name_span))
                .collect(),
            span: name_span,
        };
        self.expect(Tok::LBrace, "'{'")?;
        let mut methods = Vec::new();
        self.skip_separators()?;
        while self.peek() != &Tok::RBrace {
            let attrs = self.attributes()?;
            check_places(&attrs, Place::Function)?;
            let mut f = self.fn_decl_in(Some(&self_ty), true, None)?;
            f.attrs = attrs;
            if !f.generics.is_empty() {
                return Err(CompileError::new(
                    f.span,
                    "a trait's methods cannot have type parameters of their own yet",
                ));
            }
            let has_self = f.params.first().is_some_and(|p| p.name == "self");
            let required = matches!(f.body.kind, ExprKind::Hole(ref h) if h == TRAIT_NO_BODY);
            f.owner = Some(Owner {
                self_ty: self_ty.clone(),
                trait_name: Some((name.clone(), name_span)),
                method: f.name.clone(),
                has_self,
                required,
                impl_span: span,
                public: false,
                derived: false,
            });
            f.name = format!("{name}.{}", f.name);
            f.generics.splice(
                0..0,
                std::iter::once("Self".to_string()).chain(generics.iter().cloned()),
            );
            f.bounds.splice(
                0..0,
                std::iter::once(vec![bound.clone()]).chain(generics.iter().map(|_| Vec::new())),
            );
            methods.push(f);
            self.skip_separators()?;
        }
        self.bump();
        Ok(TraitDecl {
            name,
            about,
            prelude: false,
            generics,
            public: false,
            package: String::new(),
            methods,
            span,
        })
    }

    fn generics(&mut self) -> PResult<Vec<String>> {
        let mut names = Vec::new();
        if self.eat(&Tok::LBracket) {
            loop {
                let (name, span) = self.upper("a type parameter name")?;
                if names.contains(&name) {
                    return Err(CompileError::new(
                        span,
                        format!("duplicate type parameter '{name}'"),
                    ));
                }
                names.push(name);
                if !self.more(&Tok::RBracket)? {
                    break;
                }
            }
            self.expect(Tok::RBracket, "']'")?;
        }
        Ok(names)
    }

    // ---------------------------------------------------------------- items

    /// `@experimental(markup, ...)` lines at the top of a file, before its
    /// imports: the names it gives, which the loader checks.
    fn experimental(&mut self) -> PResult<Vec<(String, Span)>> {
        let mut out = Vec::new();
        while self.peek() == &Tok::At
            && matches!(self.peek_at(1), Tok::Lower(w) if w == "experimental")
        {
            self.bump();
            self.bump();
            self.expect(Tok::LParen, "'('")?;
            loop {
                let (name, span) =
                    self.lower("the name of an experimental feature, such as `markup`")?;
                out.push((name, span));
                if !self.more(&Tok::RParen)? {
                    break;
                }
            }
            self.expect(Tok::RParen, "')'")?;
            self.skip_semis();
        }
        Ok(out)
    }

    /// The `@name(argument, ...)` lines before a declaration (SPEC §4,
    /// attributes).
    fn attributes(&mut self) -> PResult<Vec<Attribute>> {
        let mut out: Vec<Attribute> = Vec::new();
        while self.peek() == &Tok::At {
            let span = self.bump().span;
            let (name, _) = self.lower("an attribute name, such as `@allow`")?;
            if name == "experimental" {
                return Err(CompileError::new(
                    span,
                    "`@experimental(...)` goes at the top of a file, before its imports"
                        .to_string(),
                ));
            }
            if !ATTRIBUTES.contains(&name.as_str()) {
                return Err(CompileError::new(
                    span,
                    format!(
                        "unknown attribute '@{name}'; the attributes are @allow, @arg, @column, @database, @health, @json, @route, @table and @xml"
                    ),
                ));
            }
            self.expect(Tok::LParen, "'('")?;
            let mut args: Vec<AttrArg> = Vec::new();
            // `@route("/todos/:id")`: the path, its one argument.
            if name == "route"
                && let Tok::Str(path) = self.peek().clone()
            {
                let at = self.bump().span;
                self.expect(Tok::RParen, "')': `@route` takes the path alone")?;
                out.push(Attribute {
                    name,
                    args: vec![AttrArg {
                        name: "path".to_string(),
                        value: Some(AttrValue::Str(path)),
                        span: at,
                    }],
                    span,
                });
                self.skip_semis();
                continue;
            }
            // `@table("orders", ...)`: the table's name, then what is named;
            // `@database("billing")`: the database's; `@column("total")`: the
            // column's.
            if matches!(name.as_str(), "table" | "database" | "column")
                && let Tok::Str(table) = self.peek().clone()
            {
                let at = self.bump().span;
                args.push(AttrArg {
                    name: "name".to_string(),
                    value: Some(AttrValue::Str(table)),
                    span: at,
                });
                if !self.more(&Tok::RParen)? {
                    self.expect(Tok::RParen, "')'")?;
                    self.skip_semis();
                    out.push(Attribute { name, args, span });
                    continue;
                }
            }
            loop {
                // (`in` is a keyword everywhere else.)
                let (arg, arg_span) = if name == "table" && self.peek() == &Tok::In {
                    ("in".to_string(), self.bump().span)
                } else {
                    self.lower("an argument name")?
                };
                let value = if name == "table" && arg == "in" {
                    self.expect(Tok::Colon, "':' and the type that marks the database")?;
                    match self.type_expr()? {
                        TypeExpr::Named(n, types, _) if types.is_empty() => {
                            Some(AttrValue::Type(n))
                        }
                        _ => {
                            return Err(CompileError::new(
                                arg_span,
                                "`in` takes the type that marks the database: `@table(\"orders\", in: Billing)`",
                            ));
                        }
                    }
                } else if self.eat(&Tok::Colon) {
                    let value = match self.peek().clone() {
                        Tok::Str(s) => AttrValue::Str(s),
                        Tok::Int(n) => AttrValue::Int(n),
                        Tok::Float(x) => AttrValue::Float(x),
                        Tok::True => AttrValue::Bool(true),
                        Tok::False => AttrValue::Bool(false),
                        _ => {
                            return Err(self.unexpected(
                                "a value: a string, an integer, a float, true or false",
                            ));
                        }
                    };
                    self.bump();
                    Some(value)
                } else {
                    None
                };
                if args.iter().any(|a| a.name == arg) {
                    return Err(CompileError::new(
                        arg_span,
                        format!("'{arg}' is given twice in `@{name}`"),
                    ));
                }
                args.push(AttrArg {
                    name: arg,
                    value,
                    span: arg_span,
                });
                if !self.more(&Tok::RParen)? {
                    break;
                }
            }
            self.expect(Tok::RParen, "')'")?;
            if name == "allow"
                && let Some(a) = args.iter().find(|a| a.value.is_some())
            {
                return Err(CompileError::new(
                    a.span,
                    "`@allow` takes lint rule names, such as `@allow(unused_variable)`",
                ));
            }
            if name == "health"
                && let Some(a) = args.iter().find(|a| a.name != "ready" || a.value.is_some())
            {
                return Err(CompileError::new(
                    a.span,
                    "`@health` takes `ready`: `@health(ready)` marks the program's readiness check",
                ));
            }
            self.skip_semis();
            out.push(Attribute { name, args, span });
        }
        Ok(out)
    }

    fn item(&mut self) -> PResult<Item> {
        let attrs = self.attributes()?;
        let newtype = |i: usize| matches!(self.peek_at(i), Tok::Lower(w) if w == "newtype");
        let function = match self.peek() {
            Tok::Pub => {
                !matches!(self.peek_at(1), Tok::Struct | Tok::Enum)
                    && !matches!(self.peek_at(1), Tok::Lower(w) if w == "trait" || w == "capability" || w == "newtype" || w == "const")
            }
            Tok::Fn => true,
            Tok::Lower(w) => {
                (w == "test" || w == "bench" || w == "extern")
                    && matches!(self.peek_at(1), Tok::Str(_))
            }
            _ => false,
        };
        match self.peek() {
            Tok::Struct | Tok::Enum => {}
            Tok::Pub if matches!(self.peek_at(1), Tok::Struct | Tok::Enum) => {}
            Tok::Pub if newtype(1) => {}
            _ if newtype(0) => {}
            _ if self.type_modifiers().is_some() => {}
            _ if function => check_places(&attrs, Place::Function)?,
            _ => check_places(&attrs, Place::Elsewhere)?,
        }
        let mut item = self.declaration(attrs.clone())?;
        if let Item::Fn(f) = &mut item {
            // A constant's mark stays, after those written.
            let marks = std::mem::replace(&mut f.attrs, attrs);
            f.attrs.extend(marks);
        }
        Ok(item)
    }

    /// `capability Name`, after any `pub`.
    fn capability_decl(&mut self, public: bool) -> PResult<Item> {
        let start = self.bump().span;
        let (name, _) = self.upper("the capability's name")?;
        Ok(Item::Capability(CapabilityDecl {
            name,
            public,
            package: String::new(),
            span: start,
        }))
    }

    /// If a type is declared here with modifiers (`pub opaque linear
    /// struct`, in that order): whether it is public, and the attributes
    /// its modifiers are kept as.
    fn type_modifiers(&self) -> Option<(bool, Vec<&'static str>)> {
        let public = self.peek() == &Tok::Pub;
        let mut i = public as usize;
        let mut mods = Vec::new();
        for (word, attr) in TYPE_MODIFIERS.into_iter().zip([OPAQUE_ATTR, LINEAR_ATTR]) {
            if matches!(self.peek_at(i), Tok::Lower(w) if w == word) {
                mods.push(attr);
                i += 1;
            }
        }
        let typed = matches!(self.peek_at(i), Tok::Struct | Tok::Enum)
            || matches!(self.peek_at(i), Tok::Lower(w) if w == "newtype");
        (typed && !mods.is_empty()).then_some((public, mods))
    }

    /// A declaration after its attributes; a type checks and keeps them.
    fn declaration(&mut self, mut attrs: Vec<Attribute>) -> PResult<Item> {
        if let Some((public, mods)) = self.type_modifiers() {
            if public {
                self.bump();
            }
            for attr in mods {
                let span = self.bump().span;
                attrs.push(Attribute {
                    name: attr.to_string(),
                    args: Vec::new(),
                    span,
                });
            }
            return Ok(if self.peek() == &Tok::Struct {
                let mut s = self.struct_decl(attrs)?;
                s.public = public;
                Item::Struct(s)
            } else if self.peek() != &Tok::Enum {
                let mut e = self.newtype_decl(attrs)?;
                e.public = public;
                Item::Enum(e)
            } else {
                let mut e = self.enum_decl(attrs)?;
                e.public = public;
                Item::Enum(e)
            });
        }
        match self.peek() {
            Tok::Struct => self.struct_decl(attrs).map(Item::Struct),
            Tok::Enum => self.enum_decl(attrs).map(Item::Enum),
            Tok::Pub if self.peek_at(1) == &Tok::Struct => {
                self.bump();
                let mut s = self.struct_decl(attrs)?;
                s.public = true;
                Ok(Item::Struct(s))
            }
            Tok::Pub if self.peek_at(1) == &Tok::Enum => {
                self.bump();
                let mut e = self.enum_decl(attrs)?;
                e.public = true;
                Ok(Item::Enum(e))
            }
            Tok::Lower(w) if w == "newtype" && matches!(self.peek_at(1), Tok::Upper(_)) => {
                self.newtype_decl(attrs).map(Item::Enum)
            }
            Tok::Pub
                if matches!(self.peek_at(1), Tok::Lower(w) if w == "newtype")
                    && matches!(self.peek_at(2), Tok::Upper(_)) =>
            {
                self.bump();
                let mut e = self.newtype_decl(attrs)?;
                e.public = true;
                Ok(Item::Enum(e))
            }
            Tok::Lower(w) if w == "capability" && matches!(self.peek_at(1), Tok::Upper(_)) => {
                self.capability_decl(false)
            }
            Tok::Pub
                if matches!(self.peek_at(1), Tok::Lower(w) if w == "capability")
                    && matches!(self.peek_at(2), Tok::Upper(_)) =>
            {
                self.bump();
                self.capability_decl(true)
            }
            Tok::Lower(w) if w == "trait" => self.trait_decl(self.pos).map(Item::Trait),
            Tok::Pub if matches!(self.peek_at(1), Tok::Lower(w) if w == "trait") => {
                let first = self.pos;
                self.bump();
                let mut t = self.trait_decl(first)?;
                t.public = true;
                Ok(Item::Trait(t))
            }
            Tok::Lower(w) if w == "const" => self.const_decl(false).map(Item::Fn),
            Tok::Pub if matches!(self.peek_at(1), Tok::Lower(w) if w == "const") => {
                self.bump();
                self.const_decl(true).map(Item::Fn)
            }
            Tok::Pub | Tok::Fn => self.fn_decl().map(Item::Fn),
            Tok::Lower(w) if w == "extern" && matches!(self.peek_at(1), Tok::Str(_)) => {
                self.bump();
                let Tok::Str(module) = self.bump().tok else {
                    unreachable!("the token after `extern` is a string")
                };
                if self.peek() != &Tok::Fn {
                    return Err(self.unexpected("'fn' after `extern \"module\"`"));
                }
                self.fn_decl_in(None, false, Some(module)).map(Item::Fn)
            }
            Tok::Lower(w) if w == "import" => Err(CompileError::new(
                self.span(),
                "imports come first in a file, before any function or type",
            )),
            Tok::Lower(w)
                if (w == "test" || w == "bench") && matches!(self.peek_at(1), Tok::Str(_)) =>
            {
                let kind = if w == "test" { "test" } else { "bench" };
                self.test_decl(kind).map(Item::Fn)
            }
            _ => Err(self.unexpected(
                "'fn', 'const', 'struct', 'enum', 'newtype', 'trait', 'impl', 'test' or 'bench'",
            )),
        }
    }

    /// `const name: Type = value`, after any `pub`: a function of no
    /// parameters marked [`CONST_ATTR`].
    fn const_decl(&mut self, public: bool) -> PResult<FnDecl> {
        let span = self.bump().span;
        let (name, _) = self.lower("the constant's name")?;
        if self.peek() != &Tok::Colon {
            return Err(CompileError::new(
                self.span(),
                format!("a constant says its type: `const {name}: Int = ...`"),
            ));
        }
        self.bump();
        let ret = self.ty()?;
        self.expect(Tok::Assign, "'='")?;
        let body = self.expr()?;
        Ok(FnDecl {
            package: String::new(),
            prelude: false,
            attrs: vec![Attribute {
                name: CONST_ATTR.to_string(),
                args: Vec::new(),
                span,
            }],
            name,
            generics: Vec::new(),
            bounds: Vec::new(),
            owner: None,
            effect_params: Vec::new(),
            public,
            params: Vec::new(),
            ret: Some(ret),
            effects: Vec::new(),
            contracts: Vec::new(),
            test: None,
            cases: Vec::new(),
            case_of: None,
            body,
            span,
        })
    }

    /// `test "name" [for x: T, ...] [with Caps] { ... }`: a function that
    /// returns `()`, whose parameters are the inputs `ayu test` generates
    /// (see [`crate::lower_for_tests`]). `bench "name" [with Caps] { ... }`
    /// is the same with none, under the name `bench "name"`.
    fn test_decl(&mut self, kind: &str) -> PResult<FnDecl> {
        let span = self.bump().span;
        let Tok::Str(name) = self.bump().tok else {
            unreachable!("checked by the caller")
        };
        let mut params = Vec::new();
        if self.peek() == &Tok::For {
            let at = self.bump().span;
            if kind != "test" {
                return Err(CompileError::new(
                    at,
                    "a bench takes no inputs; only a test does",
                ));
            }
            loop {
                let (pname, pspan) = self.binding("the name of an input")?;
                self.expect(Tok::Colon, "':'")?;
                let ty = self.ty()?;
                params.push(Param {
                    name: pname,
                    ty,
                    span: pspan,
                    labelled: false,
                    given: false,
                });
                if !self.eat(&Tok::Comma) {
                    break;
                }
            }
        }
        let mut effects = Vec::new();
        if self.eat(&Tok::With) {
            loop {
                effects.push(self.capability()?);
                if !self.eat(&Tok::Comma) {
                    break;
                }
            }
        }
        let (block, cases) = if kind == "test" && self.at_cases() {
            if let Some(p) = params.first() {
                return Err(CompileError::new(
                    p.span,
                    "a test with cases takes its inputs on a case: `case \"...\" for x: T { ... }`",
                ));
            }
            self.cases()?
        } else {
            (self.block()?, Vec::new())
        };
        Ok(FnDecl {
            prelude: false,
            attrs: Vec::new(),
            package: String::new(),
            name: format!("{kind} {name:?}"),
            generics: Vec::new(),
            bounds: Vec::new(),
            owner: None,
            effect_params: Vec::new(),
            public: false,
            params,
            ret: None,
            effects,
            contracts: Vec::new(),
            test: Some(name),
            cases,
            case_of: None,
            body: Expr {
                span: block.span,
                kind: ExprKind::Block(block),
            },
            span,
        })
    }

    /// `case(v)` or `case()` after `run`, in a test's `each case`.
    #[inline(never)]
    fn run_case(&mut self) -> PResult<ExprKind> {
        if !self.in_each {
            return Err(CompileError::new(
                self.tokens[self.pos - 1].span,
                "`run case` is written only in a test's `each case`",
            ));
        }
        self.bump();
        self.bump();
        let value = if self.peek() == &Tok::RParen {
            None
        } else {
            Some(Box::new(self.expr()?))
        };
        self.expect(Tok::RParen, "')'")?;
        Ok(ExprKind::RunCase(value))
    }

    /// Whether a test's `{` opens cases: `each case { ... }` or `case "...`.
    fn at_cases(&self) -> bool {
        self.peek() == &Tok::LBrace && {
            let mut i = 1;
            while self.peek_at(i) == &Tok::Semi {
                i += 1;
            }
            match (self.peek_at(i), self.peek_at(i + 1)) {
                (Tok::Lower(e), Tok::Lower(c)) => e == "each" && c == "case",
                (Tok::Lower(w), Tok::Str(_)) => w == "case",
                _ => false,
            }
        }
    }

    /// A test's `{ [each case { ... }] case "..." ... }`: its `each case`
    /// block (`{ run case() }` where it writes none) and its cases. The
    /// block says `run case` once.
    fn cases(&mut self) -> PResult<(Block, Vec<CaseDecl>)> {
        let open = self.expect(Tok::LBrace, "'{'")?;
        self.skip_semis();
        let mut each = None;
        if matches!(self.peek(), Tok::Lower(w) if w == "each") {
            let at = self.bump().span;
            self.bump(); // `case`, checked by `at_cases`
            self.in_each = true;
            let block = self.block();
            self.in_each = false;
            let mut block = block?;
            let mut runs = 0;
            let mut count = |e: &mut Expr| {
                if matches!(e.kind, ExprKind::RunCase(_)) {
                    runs += 1;
                }
            };
            for st in &mut block.stmts {
                match st {
                    Stmt::Let { value, .. } => value.walk_mut(&mut count),
                    Stmt::Expr(e) => e.walk_mut(&mut count),
                }
            }
            if let Some(t) = &mut block.tail {
                t.walk_mut(&mut count);
            }
            if runs != 1 {
                return Err(CompileError::new(
                    at,
                    if runs == 0 {
                        "`each case` says `run case` once, where a case runs; it says none"
                    } else {
                        "`each case` says `run case` once, where a case runs; it says it more than once"
                    },
                ));
            }
            each = Some(block);
            self.skip_semis();
        }
        let mut cases: Vec<CaseDecl> = Vec::new();
        while self.peek() != &Tok::RBrace {
            match (self.peek().clone(), self.peek_at(1).clone()) {
                (Tok::Lower(w), Tok::Str(name)) if w == "case" => {
                    let span = self.bump().span;
                    self.bump();
                    if cases.iter().any(|k| k.name == name) {
                        return Err(CompileError::new(
                            span,
                            format!("the test has a case named {name:?} before this one"),
                        ));
                    }
                    let param = if self.eat(&Tok::LParen) {
                        let (pname, pspan) =
                            self.binding("the name of the value `run case` gives")?;
                        self.expect(Tok::Colon, "':'")?;
                        let ty = self.ty()?;
                        self.expect(Tok::RParen, "')'")?;
                        Some(Param {
                            name: pname,
                            ty,
                            span: pspan,
                            labelled: false,
                            given: false,
                        })
                    } else {
                        None
                    };
                    let mut inputs = Vec::new();
                    if self.eat(&Tok::For) {
                        loop {
                            let (pname, pspan) = self.binding("the name of an input")?;
                            self.expect(Tok::Colon, "':'")?;
                            let ty = self.ty()?;
                            inputs.push(Param {
                                name: pname,
                                ty,
                                span: pspan,
                                labelled: false,
                                given: false,
                            });
                            if !self.eat(&Tok::Comma) {
                                break;
                            }
                        }
                    }
                    let body = self.block()?;
                    cases.push(CaseDecl {
                        name,
                        param,
                        inputs,
                        body,
                        span,
                    });
                }
                (Tok::Lower(e), Tok::Lower(c)) if e == "each" && c == "case" => {
                    return Err(CompileError::new(
                        self.span(),
                        if cases.is_empty() {
                            "a test has one `each case`"
                        } else {
                            "`each case` comes first in a test, before its cases"
                        },
                    ));
                }
                _ => {
                    return Err(self.unexpected(
                        "`case \"name\" { ... }`: a test with cases holds only `each case` and its cases",
                    ));
                }
            }
            self.skip_semis();
        }
        self.bump();
        if cases.is_empty() {
            return Err(CompileError::new(
                open,
                "a test with `each case` has at least one `case \"...\" { ... }`",
            ));
        }
        let each = each.unwrap_or_else(|| Block {
            stmts: vec![Stmt::Expr(Expr {
                kind: ExprKind::RunCase(None),
                span: open,
            })],
            tail: None,
            span: open,
        });
        Ok((each, cases))
    }

    /// `derives Eq, Show`, after a type's name and parameters.
    fn derives(&mut self) -> PResult<Vec<(String, Span)>> {
        let mut out = Vec::new();
        if matches!(self.peek(), Tok::Lower(w) if w == "derives") {
            self.bump();
            loop {
                out.push(self.upper("a trait to derive (Eq, Ord or Show)")?);
                if !self.eat(&Tok::Comma) {
                    break;
                }
            }
        }
        Ok(out)
    }

    fn struct_decl(&mut self, attrs: Vec<Attribute>) -> PResult<StructDecl> {
        let span = self.expect(Tok::Struct, "'struct'")?;
        let (name, _) = self.upper("a struct name")?;
        let at = self.span();
        let (generics, bounds, effect_params) = self.fn_generics()?;
        if bounds.iter().any(|b| !b.is_empty()) {
            return Err(CompileError::new(
                at,
                "a struct's type parameters take no traits; its functions say what they need",
            ));
        }
        if effect_params.len() > 1 {
            return Err(CompileError::new(
                at,
                "a struct takes one capability variable, for now",
            ));
        }
        if self.peek() == &Tok::Assign {
            if !effect_params.is_empty() {
                return Err(CompileError::new(
                    at,
                    "a derived struct takes no capability variable",
                ));
            }
            return self.derived_struct(name, generics, attrs, span);
        }
        let derives = self.derives()?;
        let reads = Reads::of(&derives);
        check_places(&attrs, Place::Type(&name, reads))?;
        self.expect(Tok::LBrace, "'{'")?;
        let mut fields = Vec::new();
        self.skip_separators()?;
        while self.peek() != &Tok::RBrace {
            let mut field_attrs = self.attributes()?;
            check_places(&field_attrs, Place::Type(&name, reads))?;
            if matches!(self.peek(), Tok::Lower(w) if w == "private")
                && matches!(self.peek_at(1), Tok::Lower(_))
            {
                let span = self.bump().span;
                field_attrs.push(Attribute {
                    name: PRIVATE_ATTR.to_string(),
                    args: Vec::new(),
                    span,
                });
            }
            let (fname, fspan) = self.lower("a field name")?;
            self.expect(Tok::Colon, "':'")?;
            let ty = self.ty()?;
            fields.push(Field {
                name: fname,
                ty,
                attrs: field_attrs,
                span: fspan,
            });
            if !matches!(self.peek(), Tok::Semi | Tok::Comma | Tok::RBrace) {
                return Err(self.unexpected("',' or a new line"));
            }
            self.skip_separators()?;
        }
        self.bump();
        let invariants = if self.peek() == &Tok::Where {
            self.struct_where()?
        } else {
            Vec::new()
        };
        Ok(StructDecl {
            name,
            public: false,
            package: String::new(),
            generics,
            effect_params,
            derives,
            fields,
            invariants,
            attrs,
            derivation: None,
            span,
        })
    }

    /// `where cond` after a struct's fields: what holds of every value of it.
    /// A condition joined by `&&` at its top is its parts, each a clause of
    /// its own (checked, and reported, on its own); one with `||`, `|>` or
    /// `..` at its top is one.
    fn struct_where(&mut self) -> PResult<Vec<Contract>> {
        let span = self.bump().span;
        // Whether the clause, to the end of its line, has such an operator
        // outside brackets.
        let mut depth = 0usize;
        let mut whole = false;
        for t in &self.tokens[self.pos..] {
            match t.tok {
                Tok::LParen | Tok::LBracket | Tok::LBrace => depth += 1,
                Tok::RParen | Tok::RBracket | Tok::RBrace => depth = depth.saturating_sub(1),
                Tok::Semi | Tok::Eof if depth == 0 => break,
                Tok::OrOr | Tok::Pipe | Tok::DotDot | Tok::DotDotEq if depth == 0 => whole = true,
                _ => {}
            }
        }
        if whole {
            return Ok(vec![self.contract(ContractKind::Invariant, span, None)?]);
        }
        let saved = std::mem::replace(&mut self.no_struct, true);
        let parts = self.nested(|p| {
            let mut parts = Vec::new();
            loop {
                let (from, at) = (p.tokens[p.pos].start, p.span());
                let expr = p.binary(2)?;
                parts.push(Contract {
                    kind: ContractKind::Invariant,
                    expr,
                    text: p.src[from..p.tokens[p.pos - 1].end].to_string(),
                    span: at,
                    visible_params: None,
                });
                if !p.eat(&Tok::AndAnd) {
                    return Ok(parts);
                }
            }
        });
        self.no_struct = saved;
        parts
    }

    /// `struct NewUser = User omit(id) derives Json`, after the name and its
    /// type parameters: a struct whose fields `crate::derived` copies from
    /// others once every package is loaded. Its parts are joined by `+`
    /// (`= Order pick(id) + User pick(id as user_id)`), and one alone needs a
    /// rule. Its `derives` clause is checked here, and expanded then.
    fn derived_struct(
        &mut self,
        name: String,
        generics: Vec<String>,
        attrs: Vec<Attribute>,
        span: Span,
    ) -> PResult<StructDecl> {
        self.bump();
        let mut parts = Vec::new();
        loop {
            parts.push(self.derived_part()?);
            if !self.eat(&Tok::Plus) {
                break;
            }
        }
        let word = |p: &Self, w: &str| matches!(p.peek(), Tok::Lower(x) if x == w);
        let bare = matches!(parts.last(), Some(p) if matches!(p.selection, Selection::All));
        if parts.len() == 1 && bare && !word(self, "partial") {
            return Err(self.unexpected("`omit(...)`, `pick(...)`, `partial` or `+`"));
        }
        let partial = word(self, "partial");
        if partial {
            self.bump();
        }
        let derives = self.derives()?;
        if !matches!(self.peek(), Tok::Semi | Tok::Eof) {
            let what = if !derives.is_empty() {
                "a new line"
            } else if partial {
                "`derives` or a new line"
            } else if bare {
                "`omit(...)`, `pick(...)`, `+`, `partial`, `derives` or a new line"
            } else {
                "`+`, `partial`, `derives` or a new line"
            };
            return Err(self.unexpected(what));
        }
        let reads = Reads::of(&derives);
        check_places(&attrs, Place::Type(&name, reads))?;
        crate::derive::check_clause(&derives, &self.packages)?;
        Ok(StructDecl {
            name,
            public: false,
            package: String::new(),
            generics,
            effect_params: Vec::new(),
            derives,
            fields: Vec::new(),
            invariants: Vec::new(),
            attrs,
            derivation: Some(Derivation { parts, partial }),
            span,
        })
    }

    /// `User pick(id as user_id, email)`, `Paged[T] omit(cursor)` or
    /// `User`: one part of a derived struct.
    fn derived_part(&mut self) -> PResult<DerivedPart> {
        let package = self.package_prefix();
        let (mut source, source_span) = self.upper("the struct to derive from")?;
        if let Some(path) = package {
            source = format!("{path}.{source}");
        }
        let mut args = Vec::new();
        if self.eat(&Tok::LBracket) {
            loop {
                args.push(self.ty()?);
                if !self.more(&Tok::RBracket)? {
                    break;
                }
            }
            self.expect(Tok::RBracket, "']'")?;
        }
        let word = |p: &Self, w: &str| matches!(p.peek(), Tok::Lower(x) if x == w);
        let selection = if word(self, "omit") || word(self, "pick") {
            let omit = word(self, "omit");
            self.bump();
            self.expect(Tok::LParen, "'('")?;
            let mut names: Vec<Picked> = Vec::new();
            loop {
                let (field, at) = self.lower("a field name")?;
                if names.iter().any(|n| n.name == field) {
                    return Err(CompileError::new(at, format!("'{field}' is named twice")));
                }
                let mut rename = None;
                if word(self, "as") {
                    if omit {
                        return Err(CompileError::new(
                            self.span(),
                            "a field is renamed only in `pick(...)`: `pick(x as y)`",
                        ));
                    }
                    self.bump();
                    let (to, to_at) = self.lower("the field's new name")?;
                    if to == field {
                        return Err(CompileError::new(
                            to_at,
                            format!("'{field}' is renamed to itself"),
                        ));
                    }
                    rename = Some((to, to_at));
                }
                names.push(Picked {
                    name: field,
                    span: at,
                    rename,
                });
                if !self.more(&Tok::RParen)? {
                    break;
                }
            }
            self.expect(Tok::RParen, "')'")?;
            if omit {
                Selection::Omit(names.into_iter().map(|n| (n.name, n.span)).collect())
            } else {
                Selection::Pick(names)
            }
        } else {
            Selection::All
        };
        Ok(DerivedPart {
            source: TypeExpr::Named(source, args, source_span),
            selection,
        })
    }

    /// `newtype UserId = Int derives Eq, Show`: an enum with one
    /// constructor, named as the type, holding the base type (see
    /// [`NEWTYPE_ATTR`]).
    fn newtype_decl(&mut self, mut attrs: Vec<Attribute>) -> PResult<EnumDecl> {
        let span = self.bump().span;
        let (name, name_span) = self.upper("the newtype's name")?;
        let generics = self.generics()?;
        self.expect(Tok::Assign, "'=' and the type it wraps")?;
        let base = self.ty()?;
        let derives = self.derives()?;
        let reads = Reads::of(&derives);
        check_places(&attrs, Place::Type(&name, reads))?;
        attrs.push(Attribute {
            name: NEWTYPE_ATTR.to_string(),
            args: Vec::new(),
            span,
        });
        Ok(EnumDecl {
            name: name.clone(),
            public: false,
            package: String::new(),
            generics,
            derives,
            variants: vec![Variant {
                name,
                fields: vec![(None, base)],
                attrs: Vec::new(),
                span: name_span,
            }],
            attrs,
            span,
        })
    }

    fn enum_decl(&mut self, attrs: Vec<Attribute>) -> PResult<EnumDecl> {
        let span = self.expect(Tok::Enum, "'enum'")?;
        let (name, _) = self.upper("an enum name")?;
        let generics = self.generics()?;
        let derives = self.derives()?;
        let reads = Reads::of(&derives);
        check_places(&attrs, Place::Type(&name, reads))?;
        self.expect(Tok::LBrace, "'{'")?;
        let mut variants = Vec::new();
        self.skip_separators()?;
        while self.peek() != &Tok::RBrace {
            let variant_attrs = self.attributes()?;
            check_places(&variant_attrs, Place::Type(&name, reads))?;
            let (vname, vspan) = self.upper("a variant name")?;
            let mut fields = Vec::new();
            if self.eat(&Tok::LParen) {
                while self.peek() != &Tok::RParen {
                    // Either `name: Type` or just `Type`.
                    let fname =
                        if matches!(self.peek(), Tok::Lower(_)) && self.peek_at(1) == &Tok::Colon {
                            let (n, _) = self.lower("a field name")?;
                            self.bump();
                            Some(n)
                        } else {
                            None
                        };
                    fields.push((fname, self.ty()?));
                    if !self.more(&Tok::RParen)? {
                        break;
                    }
                }
                self.expect(Tok::RParen, "')'")?;
            }
            variants.push(Variant {
                name: vname,
                fields,
                attrs: variant_attrs,
                span: vspan,
            });
            if !matches!(self.peek(), Tok::Semi | Tok::Comma | Tok::RBrace) {
                return Err(self.unexpected("',' or a new line"));
            }
            self.skip_separators()?;
        }
        self.bump();
        Ok(EnumDecl {
            name,
            public: false,
            package: String::new(),
            generics,
            derives,
            variants,
            attrs,
            span,
        })
    }

    fn fn_decl(&mut self) -> PResult<FnDecl> {
        self.fn_decl_in(None, false, None)
    }

    /// A function; in an `impl` or a trait, a method of `self_ty`, whose
    /// first parameter may be `self` and whose types may say `Self`. In a
    /// trait, the body may be left out. A function `extern` from `module`
    /// has none: the host provides it.
    fn fn_decl_in(
        &mut self,
        self_ty: Option<&TypeExpr>,
        in_trait: bool,
        module: Option<String>,
    ) -> PResult<FnDecl> {
        let span = self.span();
        let public = self.eat(&Tok::Pub);
        self.expect(Tok::Fn, "'fn'")?;
        let (name, _) = self.lower("a function name")?;
        let (generics, bounds, effect_params) = self.fn_generics()?;
        self.expect(Tok::LParen, "'('")?;
        let mut params = Vec::new();
        let mut patterns = Vec::new();
        // `where` clauses on parameters and on the return type come first.
        let mut param_contracts = Vec::new();
        // After `*`: the parameters are labelled.
        let mut labelled = false;
        while self.peek() != &Tok::RParen {
            if let (Some(st), Tok::Lower(w)) = (self_ty, self.peek())
                && w == "self"
                && params.is_empty()
                && self.peek_at(1) != &Tok::Colon
            {
                let pspan = self.bump().span;
                params.push(Param {
                    name: "self".to_string(),
                    ty: st.clone(),
                    span: pspan,
                    labelled: false,
                    given: false,
                });
                if !self.more(&Tok::RParen)? {
                    break;
                }
                continue;
            }
            if self.peek() == &Tok::Star {
                let span = self.bump().span;
                if labelled {
                    return Err(CompileError::new(
                        span,
                        "`*` is written once: every parameter after it is labelled",
                    ));
                }
                labelled = true;
                if self.peek() != &Tok::RParen {
                    self.expect(Tok::Comma, "','")?;
                }
                if self.peek() == &Tok::RParen {
                    return Err(CompileError::new(
                        span,
                        "`*` goes before the labelled parameters, as in `fn div(self, other: Decimal, *, scale: Int)`; without any, leave it out",
                    ));
                }
                continue;
            }
            if labelled && self.at_param_pattern() {
                return Err(CompileError::new(
                    self.span(),
                    "a labelled parameter is a name, its label; take the value apart in the body",
                ));
            }
            // `given lang: Lang`, of a part's `view`.
            let given = matches!((self.peek(), self.peek_at(1)),
                (Tok::Lower(w), Tok::Lower(_)) if w == "given");
            if given {
                let at = self.bump().span;
                if self_ty.is_none() || in_trait || name != "view" || params.is_empty() {
                    return Err(CompileError::new(
                        at,
                        "`given` is for a parameter of a part's `view`, as in `fn view(self, given lang: Lang) -> html.Html[...]`: what draws the part gives it",
                    ));
                }
            }
            let (pname, pspan) = if self.at_param_pattern() {
                self.param_pattern(params.len(), &mut patterns)?
            } else {
                self.binding("a parameter name")?
            };
            if pname == "self" {
                return Err(CompileError::new(
                    pspan,
                    "`self` is the first parameter of a method in an `impl` or a trait",
                ));
            }
            self.expect(Tok::Colon, "':'")?;
            let ty = self.ty()?;
            let ty = match self_ty {
                Some(st) if !in_trait => ty.replace_self(st),
                _ => ty,
            };
            if given && gives_markup(&ty) {
                return Err(CompileError::new(
                    ty.span(),
                    format!(
                        "`{pname}` is markup, which is given to one part: write it in the part's tag, without `given`"
                    ),
                ));
            }
            if self.peek() == &Tok::Where {
                let span = self.bump().span;
                let c = self.contract(ContractKind::Requires, span, Some(params.len() + 1))?;
                param_contracts.push(c);
            }
            params.push(Param {
                name: pname,
                ty,
                span: pspan,
                labelled,
                given,
            });
            if !self.more(&Tok::RParen)? {
                break;
            }
        }
        self.expect(Tok::RParen, "')'")?;
        if name == "with"
            && (params.iter().all(|p| p.name == "self") || params.iter().any(|p| p.labelled))
        {
            return Err(CompileError::new(
                span,
                "`x.with(field: value)` changes the fields of a struct that `derives With`: name this function something else, or give it parameters without labels alone",
            ));
        }
        let ret = if self.eat(&Tok::Arrow) {
            Some(self.ty()?)
        } else {
            None
        };
        let ret = match (ret, self_ty) {
            (Some(r), Some(st)) if !in_trait => Some(r.replace_self(st)),
            (r, _) => r,
        };
        if ret.is_some() && self.peek() == &Tok::Where {
            let span = self.bump().span;
            param_contracts.push(self.contract(ContractKind::Ensures, span, None)?);
        }
        // The rest of the header: `with ...`, then `requires` / `ensures` clauses. Each may
        // start on a new line, and so may the body (`= ...`, or `{` after clauses).
        let mut effects = Vec::new();
        // The `where` clauses of the parameters and the return type: `with`
        // may follow them, but no `requires` or `ensures`.
        let in_signature = param_contracts.len();
        let mut contracts = param_contracts;
        loop {
            if self.peek() == &Tok::Semi {
                let next = self.peek_past_semis();
                let continues =
                    matches!(next, Tok::With | Tok::Requires | Tok::Ensures | Tok::Assign)
                        || self.same_as_past_semis()
                        || (next == &Tok::LBrace && !contracts.is_empty());
                if !continues {
                    break;
                }
                self.skip_semis();
            }
            match self.peek() {
                Tok::With if effects.is_empty() && contracts.len() == in_signature => {
                    self.bump();
                    loop {
                        let (name, span) = self.capability()?;
                        effects.push((name, span));
                        if !self.eat(&Tok::Comma) {
                            break;
                        }
                    }
                }
                Tok::Requires | Tok::Ensures => {
                    let kind = if self.peek() == &Tok::Requires {
                        ContractKind::Requires
                    } else {
                        ContractKind::Ensures
                    };
                    let span = self.bump().span;
                    contracts.push(self.contract(kind, span, None)?);
                }
                _ if self.at_cost(self.pos) => contracts.push(self.cost()?),
                _ if self.at_same_as() => {
                    let span = self.bump().span;
                    self.bump();
                    let (name, at) = self.lower("the name of a function")?;
                    contracts.push(Contract {
                        kind: ContractKind::Same,
                        expr: Expr {
                            kind: ExprKind::Var(name.clone()),
                            span: at,
                        },
                        text: name,
                        span,
                        visible_params: None,
                    });
                }
                _ => break,
            }
        }
        let body_from = self.pos;
        let mut written = true;
        let body = if let Some(module) = module {
            // Calling the host's code is what `Ffi` allows (§4).
            if !effects.iter().any(|(e, _)| e == "Ffi") {
                effects.push(("Ffi".to_string(), span));
            }
            written = false;
            if matches!(self.peek(), Tok::Assign | Tok::LBrace) {
                return Err(CompileError::new(
                    self.span(),
                    "an `extern` function has no body: the host provides it",
                ));
            }
            Expr {
                span,
                kind: ExprKind::Hole(format!("{EXTERN_BODY}{module}")),
            }
        } else if self.eat(&Tok::Assign) {
            self.skip_semis();
            self.expr()?
        } else if in_trait && matches!(self.peek(), Tok::Semi | Tok::RBrace) {
            Expr {
                span,
                kind: ExprKind::Hole(TRAIT_NO_BODY.to_string()),
            }
        } else {
            let block = self.block()?;
            Expr {
                span: block.span,
                kind: ExprKind::Block(block),
            }
        };
        if written && !in_trait && generics.is_empty() && effect_params.is_empty() {
            self.bodies.push((span, name.clone(), body_from, self.pos));
        }
        let body = match_params(body, patterns)?;
        Ok(FnDecl {
            package: String::new(),
            prelude: false,
            attrs: Vec::new(),
            name,
            generics,
            bounds,
            owner: None,
            effect_params,
            public,
            params,
            ret,
            effects,
            contracts,
            test: None,
            cases: Vec::new(),
            case_of: None,
            body,
            span,
        })
    }

    // ----------------------------------------------------------- statements

    fn block(&mut self) -> PResult<Block> {
        let span = self.expect(Tok::LBrace, "'{'")?;
        // Inside braces, struct literals are allowed again.
        let saved = std::mem::replace(&mut self.no_struct, false);
        let block = self.block_rest(span);
        self.no_struct = saved;
        block
    }

    /// The statements of a block up to its `}`, which it consumes.
    ///
    /// `let (a, b) = e` (or `let Wrap(x) = e`) followed by the statements
    /// `rest` is `match e { (a, b) => { rest } }`, the value of the block.
    fn block_rest(&mut self, span: Span) -> PResult<Block> {
        let mut stmts = Vec::new();
        self.skip_semis();
        while self.peek() != &Tok::RBrace {
            if self.peek() == &Tok::Eof {
                return Err(self.unexpected("'}'"));
            }
            if self.peek() == &Tok::Let && (self.peek_at(1) == &Tok::LParen || self.at_let_ctor()) {
                let let_span = self.bump().span;
                let pat = self.pattern()?;
                self.expect(Tok::Assign, "'='")?;
                let value = self.expr()?;
                if !matches!(self.peek(), Tok::Semi | Tok::RBrace) {
                    return Err(self.unexpected("a new line or ';'"));
                }
                let rest = self.nested(|p| p.block_rest(let_span))?;
                let body = Expr {
                    kind: ExprKind::Block(rest),
                    span: let_span,
                };
                let arm = Arm {
                    pat,
                    guard: None,
                    body,
                    span: let_span,
                };
                let tail = Expr {
                    kind: ExprKind::Match(Box::new(value), vec![arm]),
                    span: let_span,
                };
                return Ok(Block {
                    stmts,
                    tail: Some(Box::new(tail)),
                    span,
                });
            }
            stmts.push(self.stmt()?);
            if !matches!(self.peek(), Tok::Semi | Tok::RBrace) {
                return Err(self.unexpected("a new line or ';'"));
            }
            self.skip_semis();
        }
        self.bump();
        let tail = match stmts.last() {
            Some(Stmt::Expr(_)) => match stmts.pop() {
                Some(Stmt::Expr(e)) => Some(Box::new(e)),
                _ => unreachable!(),
            },
            _ => None,
        };
        Ok(Block { stmts, tail, span })
    }

    fn stmt(&mut self) -> PResult<Stmt> {
        let span = self.span();
        let mutable = match self.peek() {
            Tok::Let => false,
            Tok::Var => true,
            _ => return Ok(Stmt::Expr(self.statement_expr()?)),
        };
        self.bump();
        // `let _ = e` evaluates `e` and discards it. `_` can never be read back.
        let name = if self.eat(&Tok::Underscore) {
            "_".to_string()
        } else {
            self.binding("a variable name")?.0
        };
        let ty = if self.eat(&Tok::Colon) {
            Some(self.ty()?)
        } else {
            None
        };
        self.expect(Tok::Assign, "'='")?;
        let value = self.expr()?;
        Ok(Stmt::Let {
            name,
            mutable,
            ty,
            value,
            span,
        })
    }

    /// The condition of a contract clause, after its keyword.
    fn contract(
        &mut self,
        kind: ContractKind,
        span: Span,
        visible_params: Option<usize>,
    ) -> PResult<Contract> {
        let start = self.tokens[self.pos].start;
        // Not `expr`: in `requires x = x`, the `=` starts the body.
        let saved = std::mem::replace(&mut self.no_struct, true);
        let expr = self.nested(Self::pipe);
        self.no_struct = saved;
        let expr = expr?;
        let end = self.tokens[self.pos - 1].end;
        Ok(Contract {
            kind,
            expr,
            text: self.src[start..end].to_string(),
            span,
            visible_params,
        })
    }

    // ---------------------------------------------------------- expressions

    fn expr(&mut self) -> PResult<Expr> {
        self.nested(Self::expr_here)
    }

    fn expr_here(&mut self) -> PResult<Expr> {
        self.no_assignment("")?;
        self.pipe()
    }

    /// What a statement is, where one may be: a line of a block, or what
    /// follows a `match` or `select` arm's `=>`. An assignment `name = expr`
    /// is one, and no value: `()`.
    fn statement_expr(&mut self) -> PResult<Expr> {
        if let (Tok::Lower(name), Tok::Assign) = (self.peek().clone(), self.peek_at(1)) {
            let span = self.bump().span;
            self.bump();
            let value = self.expr()?;
            return Ok(Expr {
                kind: ExprKind::Assign(name, Box::new(value)),
                span,
            });
        }
        if let (Tok::Lower(name), &Tok::AssignOp(op)) = (self.peek().clone(), self.peek_at(1)) {
            return self.assign_op(name, op);
        }
        let start = self.pos;
        let place = matches!(self.peek(), Tok::Lower(_));
        let e = self.expr()?;
        if place
            && matches!(self.peek(), Tok::Assign | Tok::AssignOp(_))
            && let Some((name, span, steps)) = place_of(&e)
        {
            return self.assign_place(start, name, span, steps);
        }
        Ok(e)
    }

    /// `p.x = expr`, `xs[i] = expr`, `m.rows[i].n += expr`, at the operator:
    /// an assignment to the variable that the place starts with, of its value
    /// with that part changed. The indexes are worked out first, each once,
    /// unless reading them again is the same.
    fn assign_place(
        &mut self,
        start: usize,
        name: String,
        span: Span,
        mut steps: Vec<PlaceStep>,
    ) -> PResult<Expr> {
        let shown = {
            let (from, to) = (self.tokens[start].start, self.tokens[self.pos - 1].end);
            self.src[from..to].to_string()
        };
        let op = match self.peek() {
            Tok::AssignOp(op) => Some(*op),
            _ => None,
        };
        let at = self.bump().span;
        let rhs = self.expr()?;
        let text = format!("{shown} {}=", op.map_or("", |op| op.symbol()));
        not_assigned_in(&rhs, &name, &text)?;
        let mut stmts = Vec::new();
        let again = |e: &Expr| {
            let mut e = e;
            while let ExprKind::Field(of, _) = &e.kind {
                e = of;
            }
            matches!(e.kind, ExprKind::Var(_) | ExprKind::Int(_))
        };
        if !steps.iter().all(|s| match s {
            PlaceStep::Index(i, _) => again(i),
            PlaceStep::Field(..) => true,
        }) {
            for step in &mut steps {
                if let PlaceStep::Index(i, _) = step {
                    let temp = Expr {
                        kind: ExprKind::Var(format!("?i{}", stmts.len())),
                        span: i.span,
                    };
                    let value = std::mem::replace(i, temp);
                    stmts.push(Stmt::Let {
                        name: format!("?i{}", stmts.len()),
                        mutable: false,
                        ty: None,
                        span: value.span,
                        value,
                    });
                }
            }
        }
        let root = Expr {
            kind: ExprKind::Var(name.clone()),
            span,
        };
        let set = Expr {
            kind: ExprKind::Assign(name, Box::new(changed_at(root, &steps, op, rhs, at))),
            span,
        };
        Self::link(&mut None, &set, [], at)?;
        if stmts.is_empty() {
            return Ok(set);
        }
        Ok(Expr {
            kind: ExprKind::Block(Block {
                stmts,
                tail: Some(Box::new(set)),
                span,
            }),
            span,
        })
    }

    /// `name += expr` is `name = name + expr`, and so for the others. The
    /// variable is read before `expr`, which cannot assign it: which of its
    /// values is added to would not be seen.
    fn assign_op(&mut self, name: String, op: BinOp) -> PResult<Expr> {
        let span = self.bump().span;
        let at = self.bump().span;
        let rhs = self.expr()?;
        not_assigned_in(&rhs, &name, &format!("{name} {}=", op.symbol()))?;
        let lhs = Expr {
            kind: ExprKind::Var(name.clone()),
            span,
        };
        Self::link(&mut None, &lhs, [&rhs], at)?;
        let value = Expr {
            kind: ExprKind::Binary(op, Box::new(lhs), Box::new(rhs)),
            span: at,
        };
        Ok(Expr {
            kind: ExprKind::Assign(name, Box::new(value)),
            span,
        })
    }

    /// An error at an assignment where a value is wanted, with `hint` for
    /// what such code usually means there.
    fn no_assignment(&self, hint: &str) -> PResult<()> {
        if let (Tok::Lower(name), Tok::Assign) = (self.peek(), self.peek_at(1)) {
            let hint = hint.replace("{name}", name);
            return Err(CompileError::new(
                self.span(),
                format!(
                    "`{name} = ...` is a statement, not a value: it goes on a line of a block or after an arm's `=>`{hint}"
                ),
            ));
        }
        if let (Tok::Lower(name), Tok::AssignOp(op)) = (self.peek(), self.peek_at(1)) {
            return Err(CompileError::new(
                self.span(),
                format!(
                    "`{name} {}= ...` is a statement, not a value: it goes on a line of a block or after an arm's `=>`",
                    op.symbol()
                ),
            ));
        }
        Ok(())
    }

    /// `x |> f(a)` is `f(x, a)`, `x |> f` is `f(x)`, and `x |> Some` is
    /// `Some(x)`; any other right side is a function value applied to `x`.
    /// The lowest precedence: `a + b |> f` is `f(a + b)`.
    fn pipe(&mut self) -> PResult<Expr> {
        let mut lhs = self.range()?;
        let mut tall = None;
        while self.peek() == &Tok::Pipe {
            let at = self.bump().span;
            let rhs = self.binary(0)?;
            // `|>` is the loosest operator, so `x |> f == y` is
            // `x |> (f == y)`: no operator gives a function, so say what was
            // meant.
            if let ExprKind::Binary(op, f, _) = &rhs.kind {
                let op = op.symbol();
                return Err(CompileError::new(
                    f.span,
                    format!(
                        "the right side of `|>` is a function, and `|>` is looser than `{op}`; write `(x |> f) {op} y`"
                    ),
                ));
            }
            Self::link(&mut tall, &lhs, [&rhs], at)?;
            let span = rhs.span;
            let first = |args: Vec<Expr>, lhs: Expr| -> Vec<Expr> {
                std::iter::once(lhs).chain(args).collect()
            };
            let kind = match rhs.kind {
                ExprKind::Call(name, args) => ExprKind::Call(name, first(args, lhs)),
                ExprKind::Var(name) => ExprKind::Call(name, vec![lhs]),
                ExprKind::Ctor(name, args) => ExprKind::Ctor(name, first(args, lhs)),
                other => ExprKind::Apply(Box::new(Expr { kind: other, span }), vec![lhs]),
            };
            lhs = Expr { kind, span };
        }
        Ok(lhs)
    }

    /// `a..b`, the Ints from `a` up to `b` (not included), is the prelude's
    /// `Range { start: a, end: b }`; `a..=b` includes `b`.
    fn range(&mut self) -> PResult<Expr> {
        let start = self.binary(0)?;
        let inclusive = match self.peek() {
            Tok::DotDot => false,
            Tok::DotDotEq => true,
            _ => return Ok(start),
        };
        let span = self.bump().span;
        let mut end = self.binary(0)?;
        if inclusive {
            let one = Expr {
                kind: ExprKind::Int(1),
                span,
            };
            end = Expr {
                kind: ExprKind::Binary(BinOp::Add, Box::new(end), Box::new(one)),
                span,
            };
        }
        Ok(Expr {
            kind: ExprKind::StructLit(
                "Range".to_string(),
                vec![
                    ("start".to_string(), start, span),
                    ("end".to_string(), end, span),
                ],
            ),
            span,
        })
    }

    fn expr_no_struct(&mut self) -> PResult<Expr> {
        let saved = std::mem::replace(&mut self.no_struct, true);
        let e = self.expr();
        self.no_struct = saved;
        e
    }

    /// Precedence climbing. Higher level binds tighter.
    fn binary(&mut self, min_level: u8) -> PResult<Expr> {
        let mut lhs = self.unary()?;
        let mut tall = None;
        let mut compared = None;
        while let Some((op, level)) = binop(self.peek()) {
            if level < min_level {
                break;
            }
            // Comparisons do not chain: `a < b < c` would compare a Bool
            // with `c`, and `a == b == c` reads as what it is not.
            if let Some((first, at)) = compared
                && at == level
            {
                let (first, second) = (BinOp::symbol(first), op.symbol());
                return Err(CompileError::new(
                    self.span(),
                    format!(
                        "comparisons do not chain: write `a {first} b && b {second} c`, or put the first in parentheses: `(a {first} b) {second} c`"
                    ),
                ));
            }
            if level == 2 || level == 3 {
                compared = Some((op, level));
            }
            let span = self.bump().span;
            let rhs = self.binary(level + 1)?;
            Self::link(&mut tall, &lhs, [&rhs], span)?;
            lhs = Expr {
                kind: ExprKind::Binary(op, Box::new(lhs), Box::new(rhs)),
                span,
            };
        }
        Ok(lhs)
    }

    fn unary(&mut self) -> PResult<Expr> {
        let span = self.span();
        let op = match self.peek() {
            Tok::Minus => UnOp::Neg,
            Tok::Bang => UnOp::Not,
            Tok::Spawn => {
                self.bump();
                let call = self.postfix()?;
                let ExprKind::Call(name, args) = call.kind else {
                    return Err(CompileError::new(
                        call.span,
                        "`spawn` takes a function call, as in `spawn work(x)`",
                    ));
                };
                return Ok(Expr {
                    kind: ExprKind::Spawn(name, args),
                    span,
                });
            }
            _ => return self.postfix(),
        };
        self.bump();
        let operand = self.nested(Self::unary)?;
        Ok(Expr {
            kind: ExprKind::Unary(op, Box::new(operand)),
            span,
        })
    }

    fn postfix(&mut self) -> PResult<Expr> {
        let mut e = self.primary()?;
        let mut tall = None;
        while matches!(self.peek(), Tok::Dot | Tok::LParen | Tok::Question) || self.at_index() {
            if self.peek() == &Tok::LBracket {
                let span = self.bump().span;
                let saved = std::mem::replace(&mut self.no_struct, false);
                let index = self.expr()?;
                self.no_struct = saved;
                self.expect(Tok::RBracket, "']'")?;
                Self::link(&mut tall, &e, [&index], span)?;
                e = Expr {
                    kind: ExprKind::Method(Box::new(e), INDEXED.into(), vec![index]),
                    span,
                };
                continue;
            }
            if self.peek() == &Tok::Question {
                let span = self.bump().span;
                Self::link(&mut tall, &e, [], span)?;
                e = Expr {
                    kind: ExprKind::Try(Box::new(e)),
                    span,
                };
                continue;
            }
            if self.peek() == &Tok::LParen {
                let span = self.span();
                let args = self.args()?;
                Self::link(&mut tall, &e, &args, span)?;
                e = Expr {
                    kind: ExprKind::Apply(Box::new(e), args),
                    span,
                };
                continue;
            }
            let span = self.bump().span;
            // `t.0`, and `t.0.1`, which lexes as `t`, `.`, `0.1`.
            if let Tok::Int(_) | Tok::Float(_) = self.peek() {
                let token = &self.tokens[self.pos];
                let text = self.src[token.start..token.end].to_string();
                if text.bytes().all(|b| b.is_ascii_digit() || b == b'.') {
                    self.bump();
                    for index in text.split('.') {
                        Self::link(&mut tall, &e, [], span)?;
                        e = Expr {
                            kind: ExprKind::Field(Box::new(e), index.to_string()),
                            span,
                        };
                    }
                    continue;
                }
            }
            let field = match self.js_name_at(0) {
                Some(n) if self.has_js() => {
                    let n = n.to_string();
                    self.bump();
                    n
                }
                _ => self.lower("a field or method name")?.0,
            };
            e = if self.peek() == &Tok::LParen {
                let args = self.args()?;
                Self::link(&mut tall, &e, &args, span)?;
                if field == "with"
                    && (args.is_empty() || args.iter().any(|a| label_of(a).is_some()))
                {
                    fields_changed(Some(e), args, span)?
                } else {
                    Expr {
                        kind: ExprKind::Method(Box::new(e), field, args),
                        span,
                    }
                }
            } else {
                Self::link(&mut tall, &e, [], span)?;
                Expr {
                    kind: ExprKind::Field(Box::new(e), field),
                    span,
                }
            };
        }
        Ok(e)
    }

    fn args(&mut self) -> PResult<Vec<Expr>> {
        self.expect(Tok::LParen, "'('")?;
        let saved = std::mem::replace(&mut self.no_struct, false);
        let mut args = Vec::new();
        while self.peek() != &Tok::RParen {
            // `scale: 2`: the argument of a labelled parameter.
            if let (Tok::Lower(_), Tok::Colon) = (self.peek(), self.peek_at(1)) {
                let span = self.span();
                let (label, _) = self.lower("a label")?;
                self.bump();
                let value = self.expr()?;
                args.push(Expr {
                    kind: ExprKind::Labelled(label, Box::new(value)),
                    span,
                });
                if !self.more(&Tok::RParen)? {
                    break;
                }
                continue;
            }
            self.no_assignment("; to give a labelled argument, write `{name}: ...`")?;
            args.push(self.expr()?);
            if !self.more(&Tok::RParen)? {
                break;
            }
        }
        self.no_struct = saved;
        self.expect(Tok::RParen, "')'")?;
        Ok(args)
    }

    /// After a function or variable name: a call, or the name as a value.
    fn call_or_var(&mut self, name: String) -> PResult<ExprKind> {
        // `run case(v)`, in a test's `each case`. (Here, not in `primary`,
        // whose frame each element of a long list adds to the stack.)
        let w = name.as_str();
        if w == "run"
            && matches!(self.peek(), Tok::Lower(w) if w == "case")
            && self.peek_at(1) == &Tok::LParen
        {
            return self.run_case();
        }
        Ok(if self.peek() == &Tok::LParen {
            ExprKind::Call(name, self.args()?)
        } else {
            ExprKind::Var(name)
        })
    }

    /// After a capitalized name: a constructor or a struct literal.
    fn upper_expr(&mut self, name: String) -> PResult<ExprKind> {
        Ok(if self.peek() == &Tok::LParen {
            ExprKind::Ctor(name, self.args()?)
        } else if self.peek() == &Tok::LBrace && !self.no_struct {
            self.struct_lit(name)?
        } else {
            ExprKind::Ctor(name, Vec::new())
        })
    }

    fn primary(&mut self) -> PResult<Expr> {
        let span = self.span();
        let kind = match self.peek().clone() {
            Tok::Int(n) => {
                self.bump();
                ExprKind::Int(n)
            }
            Tok::Float(x) => {
                self.bump();
                ExprKind::Float(x)
            }
            Tok::Char(c) => {
                self.bump();
                ExprKind::Char(c)
            }
            Tok::True => {
                self.bump();
                ExprKind::Bool(true)
            }
            Tok::Str(text) => {
                self.bump();
                ExprKind::Str(text)
            }
            Tok::Fn => {
                self.bump();
                self.expect(Tok::LParen, "'('")?;
                let mut params = Vec::new();
                let mut patterns = Vec::new();
                while self.peek() != &Tok::RParen {
                    if self.peek() == &Tok::Star {
                        return Err(CompileError::new(
                            self.span(),
                            "a lambda has no labelled parameters: `*` is for declared functions, and a closure is called by position",
                        ));
                    }
                    let (name, pspan) = if self.at_param_pattern() {
                        self.param_pattern(params.len(), &mut patterns)?
                    } else {
                        self.binding("a parameter name")?
                    };
                    let ty = if self.eat(&Tok::Colon) {
                        Some(self.ty()?)
                    } else {
                        None
                    };
                    params.push((name, ty, pspan));
                    if !self.more(&Tok::RParen)? {
                        break;
                    }
                }
                self.expect(Tok::RParen, "')'")?;
                let ret = if self.eat(&Tok::Arrow) {
                    Some(self.ty()?)
                } else {
                    None
                };
                // `with A, B`, as a function declaration writes it.
                let mut effects = Vec::new();
                if self.eat(&Tok::With) {
                    loop {
                        effects.push(self.capability()?);
                        if !self.eat(&Tok::Comma) {
                            break;
                        }
                    }
                }
                let bspan = self.span();
                let saved = std::mem::replace(&mut self.no_struct, false);
                let block = self.block();
                self.no_struct = saved;
                let body = Expr {
                    kind: ExprKind::Block(block?),
                    span: bspan,
                };
                ExprKind::Lambda {
                    params,
                    ret,
                    effects,
                    body: Box::new(match_params(body, patterns)?),
                }
            }
            Tok::MarkupOpen(_) => return self.markup_element(),
            Tok::StrStart(text) => {
                self.bump();
                let mut parts = Vec::new();
                push_text(&mut parts, text, span);
                loop {
                    let saved = std::mem::replace(&mut self.no_struct, false);
                    parts.push(self.expr()?);
                    self.no_struct = saved;
                    let at = self.span();
                    match self.bump().tok {
                        Tok::StrMid(text) => push_text(&mut parts, text, at),
                        Tok::StrEnd(text) => {
                            push_text(&mut parts, text, at);
                            break;
                        }
                        _ => {
                            return Err(CompileError::new(
                                at,
                                "expected '}' to end the interpolated expression",
                            ));
                        }
                    }
                }
                ExprKind::Template(parts)
            }
            // `t"a ${x} b"`: the text between the holes, and the holes.
            Tok::TemplateMark => {
                self.bump();
                let mut pieces = Vec::new();
                let mut holes = Vec::new();
                match self.bump().tok {
                    Tok::Str(text) => pieces.push(text),
                    Tok::StrStart(text) => {
                        pieces.push(text);
                        loop {
                            let saved = std::mem::replace(&mut self.no_struct, false);
                            holes.push(self.expr()?);
                            self.no_struct = saved;
                            let at = self.span();
                            match self.bump().tok {
                                Tok::StrMid(text) => pieces.push(text),
                                Tok::StrEnd(text) => {
                                    pieces.push(text);
                                    break;
                                }
                                _ => {
                                    return Err(CompileError::new(
                                        at,
                                        "expected '}' to end the interpolated expression",
                                    ));
                                }
                            }
                        }
                    }
                    _ => unreachable!("the lexer marks `t` only before a string"),
                }
                ExprKind::TemplateLit(pieces, holes)
            }
            Tok::False => {
                self.bump();
                ExprKind::Bool(false)
            }
            Tok::Lower(name) if let Some(module) = self.js_module(&name, span) => {
                self.bump();
                module
            }
            Tok::Lower(_) if let Some(path) = self.package_prefix() => match self.peek().clone() {
                Tok::Lower(name) => {
                    self.bump();
                    self.call_or_var(format!("{path}.{name}"))?
                }
                Tok::Upper(name) => {
                    self.bump();
                    self.upper_expr(format!("{path}.{name}"))?
                }
                _ => return Err(self.unexpected(&format!("a name from the package {path:?}"))),
            },
            // `measure { ... }`. Where a block would end the expression (a
            // condition, a scrutinee), `measure` is a name as any other.
            Tok::Lower(w)
                if w == "measure" && !self.no_struct && self.peek_at(1) == &Tok::LBrace =>
            {
                self.bump();
                let body_span = self.span();
                let body = Expr {
                    kind: ExprKind::Block(self.block()?),
                    span: body_span,
                };
                ExprKind::Measure(Box::new(body))
            }
            Tok::Lower(name) => {
                self.bump();
                self.call_or_var(name)?
            }
            Tok::Upper(name) => {
                self.bump();
                self.upper_expr(name)?
            }
            Tok::LParen => {
                self.bump();
                if self.eat(&Tok::RParen) {
                    ExprKind::Unit
                } else {
                    let saved = std::mem::replace(&mut self.no_struct, false);
                    let mut items = vec![self.expr()?];
                    while self.more(&Tok::RParen)? {
                        items.push(self.expr()?);
                    }
                    self.no_struct = saved;
                    self.expect(Tok::RParen, "')'")?;
                    if items.len() == 1 {
                        return Ok(items.pop().expect("one expression"));
                    }
                    ExprKind::Ctor(tuple_name(items.len(), span)?, items)
                }
            }
            Tok::LBrace if self.at_js_object() => self.js_object()?,
            Tok::LBrace => ExprKind::Block(self.block()?),
            // `[a, b, c]`: one level above the tallest element, however
            // many there are.
            Tok::LBracket => {
                self.bump();
                let saved = std::mem::replace(&mut self.no_struct, false);
                let mut items = Vec::new();
                while self.peek() != &Tok::RBracket {
                    items.push(self.expr()?);
                    if !self.more(&Tok::RBracket)? {
                        break;
                    }
                }
                self.no_struct = saved;
                self.expect(Tok::RBracket, "']'")?;
                ExprKind::List(items)
            }
            Tok::School => {
                self.bump();
                let deadline = if self.peek() == &Tok::LParen {
                    Some(Box::new(self.school_deadline()?))
                } else {
                    None
                };
                let body_span = self.span();
                let body = Expr {
                    kind: ExprKind::Block(self.block()?),
                    span: body_span,
                };
                ExprKind::School(Box::new(body), deadline)
            }
            Tok::If => return self.if_expr(),
            Tok::Match => {
                self.bump();
                let scrutinee = self.expr_no_struct()?;
                ExprKind::Match(Box::new(scrutinee), self.arms()?)
            }
            Tok::Select => {
                self.bump();
                self.select_arms()?
            }
            Tok::While => {
                self.bump();
                self.no_assignment(COMPARE)?;
                let cond = self.expr_no_struct()?;
                // `invariant` and `decreases` clauses, each may be on a line of its
                // own, and so may the `{` after them.
                let mut contracts = Vec::new();
                loop {
                    if self.peek() == &Tok::Semi {
                        let next = self.peek_past_semis();
                        let continues = matches!(next, Tok::Invariant | Tok::Decreases)
                            || (next == &Tok::LBrace && !contracts.is_empty());
                        if !continues {
                            break;
                        }
                        self.skip_semis();
                    }
                    let kind = match self.peek() {
                        Tok::Invariant => ContractKind::Invariant,
                        Tok::Decreases => ContractKind::Decreases,
                        _ => break,
                    };
                    let span = self.bump().span;
                    contracts.push(self.contract(kind, span, None)?);
                }
                ExprKind::While(Box::new(cond), contracts, self.block()?)
            }
            Tok::For => {
                self.bump();
                let pat = self.pattern()?;
                self.expect(Tok::In, "'in'")?;
                let iter = self.expr_no_struct()?;
                ExprKind::For(pat, Box::new(iter), self.block()?)
            }
            Tok::Hole(name) => {
                self.bump();
                ExprKind::Hole(name)
            }
            Tok::Break => {
                self.bump();
                ExprKind::Break
            }
            Tok::Continue => {
                self.bump();
                ExprKind::Continue
            }
            Tok::Return => {
                self.bump();
                let value = if matches!(self.peek(), Tok::Semi | Tok::RBrace | Tok::Comma) {
                    None
                } else {
                    Some(Box::new(self.expr()?))
                };
                ExprKind::Return(value)
            }
            // `with(open: false)`, in markup: of `self`.
            Tok::With if self.peek_at(1) == &Tok::LParen => {
                self.bump();
                let args = self.args()?;
                return fields_changed(None, args, span);
            }
            _ => return Err(self.unexpected("an expression")),
        };
        Ok(Expr { kind, span })
    }

    fn struct_lit(&mut self, name: String) -> PResult<ExprKind> {
        self.expect(Tok::LBrace, "'{'")?;
        let mut fields = Vec::new();
        self.skip_separators()?;
        while self.peek() != &Tok::RBrace {
            let (fname, fspan) = self.lower("a field name")?;
            let value = if self.eat(&Tok::Colon) {
                self.expr()?
            } else {
                // Shorthand `Point { x, y }`
                Expr {
                    kind: ExprKind::Var(fname.clone()),
                    span: fspan,
                }
            };
            fields.push((fname, value, fspan));
            if !matches!(self.peek(), Tok::Semi | Tok::Comma | Tok::RBrace) {
                return Err(self.unexpected("',' or '}'"));
            }
            self.skip_separators()?;
        }
        self.bump();
        Ok(ExprKind::StructLit(name, fields))
    }

    /// `if a { .. } else if b { .. } else { .. }`, read in a loop: a chain of
    /// `else if` takes no more of the parser's stack than one `if` does.
    fn if_expr(&mut self) -> PResult<Expr> {
        let mut links = Vec::new();
        let els = loop {
            let span = self.expect(Tok::If, "'if'")?;
            self.no_assignment(COMPARE)?;
            let cond = self.expr_no_struct()?;
            let then = self.block()?;
            links.push((span, cond, then));
            if self.peek() == &Tok::Else {
                self.bump();
                if self.peek() == &Tok::If {
                    continue;
                }
                let b = self.block()?;
                break Some(Box::new(Expr {
                    span: b.span,
                    kind: ExprKind::Block(b),
                }));
            } else if self.peek() == &Tok::Semi && self.peek_at(1) == &Tok::Else {
                return Err(CompileError::new(
                    self.tokens[self.pos + 1].span,
                    "`else` must be on the same line as the closing `}` of the `if` block",
                ));
            } else {
                break None;
            }
        };
        // Each `else if` is an `if` in the one before: a level of the tree,
        // below which the tallest of their parts stands at most.
        if links.len() > 1 {
            let mut tallest = 0;
            for (n, (span, cond, then)) in links.iter().enumerate() {
                tallest = tallest.max(height(cond)).max(block_height(then));
                if tallest + n + 1 > MAX_HEIGHT {
                    return Err(too_tall(*span));
                }
            }
            if let Some(e) = &els
                && tallest.max(height(e)) + links.len() > MAX_HEIGHT
            {
                return Err(too_tall(e.span));
            }
        }
        let mut els = els;
        for (span, cond, then) in links.into_iter().rev() {
            els = Some(Box::new(Expr {
                kind: ExprKind::If(Box::new(cond), then, els),
                span,
            }));
        }
        Ok(*els.expect("an `if` has a link"))
    }

    /// The arguments of `school(deadline: d) { ... }`, at the `(`: the
    /// deadline's expression. `deadline` is a labelled parameter like any
    /// other, checked as a call's arguments are.
    fn school_deadline(&mut self) -> PResult<Expr> {
        let span = self.span();
        let args = self.args()?;
        check_labels("school", &[("deadline", true)], &args, span)?;
        let [ms] = <[Expr; 1]>::try_from(unlabelled(&args)).expect("one argument, checked");
        Ok(ms)
    }

    /// The arms of `select { let v = ch.recv() => body, ch.recv() => body,
    /// ch.closed() => body, cancelled() => body, _ => body }`.
    ///
    /// `let` takes a pattern that matches every value, as `let` does in a
    /// block: `let (a, b) = ch.recv() => body` is `let v = ch.recv() =>
    /// match v { (a, b) => body }`.
    fn select_arms(&mut self) -> PResult<ExprKind> {
        self.expect(Tok::LBrace, "'{'")?;
        let saved = std::mem::replace(&mut self.no_struct, false);
        let mut arms = Vec::new();
        let mut default = None;
        let mut cancelled = None;
        self.skip_separators()?;
        while self.peek() != &Tok::RBrace {
            let span = self.span();
            if self.peek() == &Tok::Else {
                return Err(CompileError::new(
                    span,
                    "the arm a select runs when no other is ready is `_ => ...`, as in `match`",
                ));
            }
            if self.peek() == &Tok::Underscore && self.peek_at(1) == &Tok::FatArrow {
                self.bump();
                self.bump();
                if default.is_some() {
                    return Err(CompileError::new(span, "a select has at most one `_` arm"));
                }
                default = Some(Box::new(self.statement_expr()?));
            } else {
                let pat = if self.eat(&Tok::Let) {
                    let pat = self.pattern()?;
                    self.expect(Tok::Assign, "'='")?;
                    Some(pat)
                } else {
                    None
                };
                let head = self.statement_expr()?;
                if let ExprKind::Assign(name, _) = &head.kind {
                    return Err(CompileError::new(
                        span,
                        format!(
                            "a select arm names what it receives with `let`: `let {name} = ch.recv() => ...`"
                        ),
                    ));
                }
                let binds = matches!(&pat, Some(p) if !matches!(p.kind, PatternKind::Wild));
                // `None` for the `cancelled()` arm.
                let waits = match head.kind {
                    ExprKind::Method(obj, m, args) if m == "recv" && args.is_empty() => {
                        Some((*obj, false))
                    }
                    ExprKind::Method(obj, m, args)
                        if m == "closed" && args.is_empty() && !binds =>
                    {
                        Some((*obj, true))
                    }
                    ExprKind::Call(f, args) if f == "cancelled" && args.is_empty() && !binds => {
                        None
                    }
                    _ => {
                        return Err(CompileError::new(
                            span,
                            "a select arm waits for a value or the end of a channel: `let v = ch.recv() => ...`, `ch.recv() => ...` or `ch.closed() => ...` (or `cancelled() => ...`, `_ => ...`)",
                        ));
                    }
                };
                self.expect(Tok::FatArrow, "'=>'")?;
                let body = self.statement_expr()?;
                match waits {
                    Some((chan, closed)) => {
                        let (bind, body) = match pat {
                            Some(Pattern {
                                kind: PatternKind::Bind(name),
                                ..
                            }) => (Some(name), body),
                            Some(pat) if binds => {
                                let name = SELECT_VALUE.to_string();
                                let at = pat.span;
                                let body = Expr {
                                    kind: ExprKind::Match(
                                        Box::new(Expr {
                                            kind: ExprKind::Var(name.clone()),
                                            span: at,
                                        }),
                                        vec![Arm {
                                            pat,
                                            guard: None,
                                            body,
                                            span: at,
                                        }],
                                    ),
                                    span: at,
                                };
                                (Some(name), body)
                            }
                            _ => (None, body),
                        };
                        arms.push(SelectArm {
                            bind,
                            closed,
                            chan,
                            body,
                            span,
                        });
                    }
                    None => {
                        if cancelled.is_some() {
                            return Err(CompileError::new(
                                span,
                                "a select has at most one `cancelled()` arm",
                            ));
                        }
                        cancelled = Some(Box::new(body));
                    }
                }
            }
            if !matches!(self.peek(), Tok::Semi | Tok::Comma | Tok::RBrace) {
                return Err(self.unexpected("',' or a new line"));
            }
            self.skip_separators()?;
        }
        self.bump();
        self.no_struct = saved;
        Ok(ExprKind::Select {
            arms,
            default,
            cancelled,
        })
    }

    /// An arm's patterns: one, or alternatives (`"a" | "b"`). An arm with
    /// alternatives is read as one arm for each, with the same guard and body
    /// (SPEC §7, `match`), so an alternative may not bind a name: the body
    /// would see a different one in each.
    fn alternatives(&mut self) -> PResult<Vec<Pattern>> {
        let mut pats = vec![self.pattern()?];
        while self.eat(&Tok::Bar) {
            pats.push(self.pattern()?);
        }
        if pats.len() > 1 {
            for p in &pats {
                if let Some((name, span)) = first_binding(p) {
                    return Err(CompileError::new(
                        span,
                        format!(
                            "an alternative cannot bind a name ('{name}'): with `|`, each alternative's names would have to be the same; write an arm for each, or match on `_`"
                        ),
                    ));
                }
            }
        }
        Ok(pats)
    }

    fn arms(&mut self) -> PResult<Vec<Arm>> {
        self.expect(Tok::LBrace, "'{'")?;
        let saved = std::mem::replace(&mut self.no_struct, false);
        let mut arms = Vec::new();
        self.skip_separators()?;
        while self.peek() != &Tok::RBrace {
            let span = self.span();
            let pats = self.alternatives()?;
            let guard = if self.eat(&Tok::If) {
                Some(self.expr()?)
            } else {
                None
            };
            self.expect(Tok::FatArrow, "'=>'")?;
            let body = self.statement_expr()?;
            for pat in pats {
                arms.push(Arm {
                    pat,
                    guard: guard.clone(),
                    body: body.clone(),
                    span,
                });
            }
            if !matches!(self.peek(), Tok::Semi | Tok::Comma | Tok::RBrace) {
                return Err(self.unexpected("',' or a new line"));
            }
            self.skip_separators()?;
        }
        self.bump();
        self.no_struct = saved;
        Ok(arms)
    }

    fn pattern(&mut self) -> PResult<Pattern> {
        self.nested(Self::pattern_here)
    }

    fn pattern_here(&mut self) -> PResult<Pattern> {
        let span = self.span();
        let kind = match self.peek().clone() {
            Tok::Underscore => {
                self.bump();
                PatternKind::Wild
            }
            Tok::Lower(_) if let Some(path) = self.package_prefix() => {
                let (name, _) = self.upper(&format!("a constructor from the package {path:?}"))?;
                if self.peek() == &Tok::LBrace {
                    self.struct_pattern(format!("{path}.{name}"))?
                } else {
                    self.ctor_pattern(format!("{path}.{name}"))?
                }
            }
            Tok::Lower(name) => {
                self.binding("a variable name")?;
                PatternKind::Bind(name)
            }
            Tok::Int(n) => {
                self.bump();
                PatternKind::Int(n)
            }
            Tok::Str(text) => {
                self.bump();
                PatternKind::Str(text)
            }
            Tok::Char(c) => {
                self.bump();
                PatternKind::Char(c)
            }
            Tok::Minus => {
                self.bump();
                match self.peek().clone() {
                    Tok::Int(n) => {
                        self.bump();
                        PatternKind::Int(-n)
                    }
                    _ => return Err(self.unexpected("an integer")),
                }
            }
            Tok::True => {
                self.bump();
                PatternKind::Bool(true)
            }
            Tok::False => {
                self.bump();
                PatternKind::Bool(false)
            }
            Tok::Upper(name) => {
                self.bump();
                if self.peek() == &Tok::LBrace {
                    self.struct_pattern(name)?
                } else {
                    self.ctor_pattern(name)?
                }
            }
            // `(a, b)`: a tuple; `(p)` is `p`.
            Tok::LParen => {
                self.bump();
                let mut items = vec![self.pattern()?];
                while self.more(&Tok::RParen)? {
                    items.push(self.pattern()?);
                }
                self.expect(Tok::RParen, "')'")?;
                if items.len() == 1 {
                    return Ok(items.pop().expect("one pattern"));
                }
                PatternKind::Ctor(tuple_name(items.len(), span)?, items)
            }
            // `[]`, `[a, b]`, `[first, ..rest]`, `[..init, last]`.
            Tok::LBracket => {
                self.bump();
                let mut front = Vec::new();
                let mut rest = None;
                let mut back = Vec::new();
                while self.peek() != &Tok::RBracket {
                    if self.peek() == &Tok::DotDot {
                        let at = self.span();
                        self.bump();
                        if rest.is_some() {
                            return Err(CompileError::new(
                                at,
                                "an array pattern has one `..` part".to_string(),
                            ));
                        }
                        // `..rest` binds the part; `..` alone leaves it.
                        rest = Some(match self.peek().clone() {
                            Tok::Lower(name) => {
                                self.binding("a variable name")?;
                                Some(name)
                            }
                            Tok::Comma | Tok::RBracket => None,
                            _ => {
                                return Err(self.unexpected(
                                    "a name for the part, as in `..rest`, or `..` alone",
                                ));
                            }
                        });
                    } else if rest.is_some() {
                        back.push(self.pattern()?);
                    } else {
                        front.push(self.pattern()?);
                    }
                    if !self.more(&Tok::RBracket)? {
                        break;
                    }
                }
                self.expect(Tok::RBracket, "']'")?;
                PatternKind::Seq(Box::new(SeqPattern { front, rest, back }))
            }
            _ => return Err(self.unexpected("a pattern")),
        };
        Ok(Pattern { kind, span })
    }

    /// After a constructor's name in a pattern: its field patterns, if any.
    fn ctor_pattern(&mut self, name: String) -> PResult<PatternKind> {
        let mut subs = Vec::new();
        if self.eat(&Tok::LParen) {
            while self.peek() != &Tok::RParen {
                // `how: h`: the field named `how`.
                if let (Tok::Lower(label), Tok::Colon) = (self.peek().clone(), self.peek_at(1)) {
                    let span = self.bump().span;
                    self.bump();
                    let inner = self.pattern()?;
                    subs.push(Pattern {
                        kind: PatternKind::Labelled(label, Box::new(inner)),
                        span,
                    });
                } else {
                    subs.push(self.pattern()?);
                }
                if !self.more(&Tok::RParen)? {
                    break;
                }
            }
            self.expect(Tok::RParen, "')'")?;
        }
        Ok(PatternKind::Ctor(name, subs))
    }

    /// `Name { a, b: p }`, at the `{`: a struct's fields, each written alone
    /// (bound to a variable of its name) or with a pattern after a `:`.
    fn struct_pattern(&mut self, name: String) -> PResult<PatternKind> {
        self.expect(Tok::LBrace, "'{'")?;
        let mut fields = Vec::new();
        self.skip_separators()?;
        while self.peek() != &Tok::RBrace {
            if self.peek() == &Tok::DotDot {
                return Err(CompileError::new(self.span(), REST_PATTERN));
            }
            let (fname, fspan) = self.lower("a field name")?;
            let pat = if self.eat(&Tok::Colon) {
                self.pattern()?
            } else {
                // Shorthand: `Point { x, y }`.
                if self.packages.contains_key(&fname) {
                    return Err(CompileError::new(
                        fspan,
                        format!(
                            "'{fname}' is an imported package; bind the field to another name, as in `{fname}: v`"
                        ),
                    ));
                }
                Pattern {
                    kind: PatternKind::Bind(fname.clone()),
                    span: fspan,
                }
            };
            fields.push((fname, pat, fspan));
            if !matches!(self.peek(), Tok::Semi | Tok::Comma | Tok::RBrace) {
                return Err(self.unexpected("',' or '}'"));
            }
            self.skip_separators()?;
        }
        self.bump();
        Ok(PatternKind::Struct(name, fields))
    }
}

/// Markup (SPEC §10.4, a prototype), read into calls of `std/html`: an
/// element is `html.element(tag, attributes, parts)`, where each part is an
/// `Array[Html[M]]`; `$if` and `$match` give a part, `$for` is `html.each`.
impl Parser<'_> {
    /// The path `std/html` was imported under, which markup needs.
    fn html_path(&self, span: Span) -> PResult<String> {
        if self.packages.values().any(|p| p == "std/html") {
            Ok("std/html".to_string())
        } else {
            Err(CompileError::new(
                span,
                "markup is made of `std/html`'s values: add `import \"std/html\"`",
            ))
        }
    }

    fn markup_element(&mut self) -> PResult<Expr> {
        self.nested(Self::markup_element_here)
    }

    fn markup_element_here(&mut self) -> PResult<Expr> {
        let span = self.span();
        let Tok::MarkupOpen(tag) = self.bump().tok else {
            unreachable!("markup_element at a tag");
        };
        let html = self.html_path(span)?;
        if tag == crate::given::TAG {
            return self.markup_give(&html, span);
        }
        if lexer::is_component(&tag) {
            return self.markup_component(&tag, span);
        }
        let mut attrs = Vec::new();
        let mut named = false;
        let mut hooks = [None, None, None];
        let mut hooked = None;
        let parts = loop {
            match self.peek().clone() {
                Tok::AttrName(name) => {
                    let aspan = self.span();
                    self.bump();
                    named |= name == "name";
                    if let Some(k) = crate::js::HOOKS.iter().position(|h| *h == name) {
                        if hooks[k].is_some() {
                            return Err(CompileError::new(
                                aspan,
                                format!("`{name}` is given twice"),
                            ));
                        }
                        hooks[k] = Some(self.js_hook(&name, aspan)?);
                        hooked.get_or_insert((name, aspan));
                    } else {
                        attrs.push(self.markup_attr(&html, name, aspan)?);
                    }
                }
                Tok::SelfClose => {
                    self.bump();
                    break Vec::new();
                }
                Tok::TagEnd => {
                    self.bump();
                    let form_text = self.form_text || tag == "textarea" || tag == "option";
                    let saved = std::mem::replace(&mut self.form_text, form_text);
                    let parts = self.markup_parts(&html);
                    self.form_text = saved;
                    let parts = parts?;
                    match self.bump().tok {
                        Tok::MarkupClose(_) => break parts,
                        _ => return Err(CompileError::new(span, format!("<{tag}> is not closed"))),
                    }
                }
                _ => return Err(self.unexpected("an attribute, '>' or '/>'")),
            }
        };
        if let Some((name, at)) = hooked {
            if hooks[0].is_none() {
                return Err(CompileError::new(
                    at,
                    format!("`{name}` goes with `ayu:mount`, whose value it is given"),
                ));
            }
            attrs.extend(Self::js_attrs(&html, hooks, at));
        }
        // A form writes a named field's value into the URL: there `value` is
        // an attribute like the others, which takes no personal data.
        if named {
            for a in &mut attrs {
                if let ExprKind::Call(f, args) = &mut a.kind
                    && *f == format!("{html}.value_of")
                {
                    *f = format!("{html}.attr_of");
                    args.insert(
                        0,
                        Expr {
                            kind: ExprKind::Str("value".to_string()),
                            span: a.span,
                        },
                    );
                }
            }
        }
        let mk = |kind| Expr { kind, span };
        Ok(mk(ExprKind::Call(
            format!("{html}.element"),
            vec![
                mk(ExprKind::Str(tag)),
                mk(ExprKind::List(attrs)),
                mk(ExprKind::List(parts)),
            ],
        )))
    }

    /// `<Counter />`, `<Row ${r} name="x" to=${a} />`, after its tag: the call
    /// `<Counter` of which one it shows (a list of one, or of none) and each
    /// attribute under its label, and what is between `<Card>` and `</Card>`
    /// under `content`, as a list of parts. `crate::tags` makes it the call of its
    /// `view`, once the types are known.
    fn markup_component(&mut self, tag: &str, span: Span) -> PResult<Expr> {
        let name = match tag.split_once('.') {
            None => tag.to_string(),
            Some((alias, name)) => match self.packages.get(alias) {
                Some(path) => format!("{path}.{name}"),
                None => {
                    return Err(CompileError::new(
                        span,
                        format!("<{tag}>: '{alias}' is no imported package"),
                    ));
                }
            },
        };
        let mk = |kind| Expr { kind, span };
        let mut shown = Vec::new();
        let mut args = Vec::new();
        loop {
            let at = self.span();
            match self.bump().tok {
                Tok::SelfClose => break,
                Tok::TagEnd => {
                    let html = self.html_path(span)?;
                    let saved = std::mem::replace(&mut self.form_text, false);
                    let parts = self.markup_parts(&html);
                    self.form_text = saved;
                    let parts = parts?;
                    if !matches!(self.bump().tok, Tok::MarkupClose(_)) {
                        return Err(CompileError::new(span, format!("<{tag}> is not closed")));
                    }
                    if !parts.is_empty() {
                        let parts = Expr {
                            kind: ExprKind::Call("?parts".to_string(), parts),
                            span: at,
                        };
                        args.push(Expr {
                            kind: ExprKind::Labelled("content".to_string(), Box::new(parts)),
                            span: at,
                        });
                    }
                    break;
                }
                Tok::HoleOpen => {
                    if !shown.is_empty() || !args.is_empty() {
                        return Err(CompileError::new(
                            at,
                            format!(
                                "<{tag}> shows one value, written first: <{tag} ${{value}} ... />"
                            ),
                        ));
                    }
                    shown.push(self.markup_hole()?);
                }
                Tok::AttrName(name) => {
                    if !self.eat(&Tok::Assign) {
                        return Err(CompileError::new(
                            at,
                            format!("{name} takes a value: {name}=${{...}}"),
                        ));
                    }
                    let value = if self.eat(&Tok::HoleOpen) {
                        self.markup_hole()?
                    } else {
                        self.primary()?
                    };
                    args.push(Expr {
                        kind: ExprKind::Labelled(name, Box::new(value)),
                        span: at,
                    });
                }
                _ => return Err(CompileError::new(at, format!("<{tag}> is not closed"))),
            }
        }
        args.insert(0, mk(ExprKind::List(shown)));
        Ok(mk(ExprKind::Call(format!("<{name}"), args)))
    }

    /// `<ayu:give lang=${lang}>...</ayu:give>`, after its tag: as
    /// `?give([parts], lang: ...)`, which `crate::tags` takes away.
    fn markup_give(&mut self, html: &str, span: Span) -> PResult<Expr> {
        let tag = crate::given::TAG;
        let mk = |kind| Expr { kind, span };
        let mut args: Vec<Expr> = Vec::new();
        loop {
            let at = self.span();
            match self.bump().tok {
                Tok::SelfClose => {
                    return Err(CompileError::new(
                        at,
                        format!(
                            "<{tag}> gives to the parts between its tags: <{tag} lang=${{...}}>...</{tag}>"
                        ),
                    ));
                }
                Tok::TagEnd => break,
                Tok::AttrName(name) => {
                    if args
                        .iter()
                        .any(|a| matches!(&a.kind, ExprKind::Labelled(n, _) if *n == name))
                    {
                        return Err(CompileError::new(
                            at,
                            format!("<{tag}> gives '{name}' twice"),
                        ));
                    }
                    if !self.eat(&Tok::Assign) {
                        return Err(CompileError::new(
                            at,
                            format!("{name} takes a value: {name}=${{...}}"),
                        ));
                    }
                    let value = if self.eat(&Tok::HoleOpen) {
                        self.markup_hole()?
                    } else {
                        self.primary()?
                    };
                    args.push(Expr {
                        kind: ExprKind::Labelled(name, Box::new(value)),
                        span: at,
                    });
                }
                Tok::HoleOpen => {
                    return Err(CompileError::new(
                        at,
                        format!("<{tag}> gives each value by a name: <{tag} lang=${{...}}>"),
                    ));
                }
                _ => return Err(CompileError::new(at, format!("<{tag}> is not closed"))),
            }
        }
        if args.is_empty() {
            return Err(CompileError::new(
                span,
                format!("<{tag}> gives nothing: name what it gives, <{tag} lang=${{...}}>"),
            ));
        }
        let parts = self.markup_parts(html)?;
        if !matches!(self.bump().tok, Tok::MarkupClose(_)) {
            return Err(CompileError::new(span, format!("<{tag}> is not closed")));
        }
        args.insert(0, mk(ExprKind::List(parts)));
        Ok(mk(ExprKind::Call(crate::given::GIVE.to_string(), args)))
    }

    /// `expr }`, after a hole's `${`.
    fn markup_hole(&mut self) -> PResult<Expr> {
        let saved = std::mem::replace(&mut self.no_struct, false);
        let value = self.expr();
        self.no_struct = saved;
        let value = value?;
        self.expect(Tok::HoleClose, "'}'")?;
        Ok(value)
    }

    /// `ayu:mount=${open}`, `ayu:update=${move}` or `ayu:unmount=${close}`,
    /// after its name: the function.
    fn js_hook(&mut self, name: &str, span: Span) -> PResult<Expr> {
        if !self.has_js() {
            return Err(CompileError::new(
                span,
                format!("`{name}` gives an element to JavaScript, which needs `import \"std/js\"`"),
            ));
        }
        if self.eat(&Tok::Assign) && self.eat(&Tok::HoleOpen) {
            return self.markup_hole();
        }
        Err(CompileError::new(
            span,
            format!("`{name}` takes a function of the component: `{name}=${{...}}`"),
        ))
    }

    /// The attributes that `hooks` (those of [`Self::js_hook`], in the order
    /// `ayu:mount`, `ayu:update`, `ayu:unmount`) make: what they read, which
    /// says when they run again, and the functions themselves.
    fn js_attrs(html: &str, hooks: [Option<Expr>; 3], span: Span) -> [Expr; 2] {
        let mk = |kind| Expr { kind, span };
        let given: Vec<Expr> = hooks
            .into_iter()
            .map(|h| h.unwrap_or_else(|| mk(ExprKind::Unit)))
            .collect();
        let some = |e: Expr| mk(ExprKind::Ctor("Some".to_string(), vec![e]));
        let call = |f: &str| mk(ExprKind::Call(f.into(), given.clone()));
        let listen = vec![
            mk(ExprKind::Str("ayu:listen".into())),
            call(crate::js::READS),
        ];
        [
            some(mk(ExprKind::Ctor(format!("{html}.Prop"), listen))),
            some(call(crate::js::DRAWN)),
        ]
    }

    /// An attribute, after its name: an `Option[Attr[M]]`.
    fn markup_attr(&mut self, html: &str, name: String, span: Span) -> PResult<Expr> {
        let mk = |kind| Expr { kind, span };
        let some = |e: Expr| mk(ExprKind::Ctor("Some".to_string(), vec![e]));
        // `ayu:` marks a word of Ayu's own, which HTML does not have.
        let own = name.strip_prefix("ayu:");
        let is_own = OWN_ATTRS.contains(&own.unwrap_or(&name));
        if is_own && own.is_none() {
            return Err(CompileError::new(
                span,
                format!(
                    "markup has no '{name}': it is a word of Ayu's own, written `ayu:{name}=${{...}}`"
                ),
            ));
        }
        if !is_own && own.is_some() {
            return Err(CompileError::new(
                span,
                format!(
                    "markup has no '{name}': Ayu's own attributes are `ayu:mount`, `ayu:update`, `ayu:unmount`, `ayu:oncheck`, `ayu:onfile`, `ayu:onform` and `ayu:prevent`"
                ),
            ));
        }
        let event = own.unwrap_or(&name).strip_prefix("on").map(str::to_string);
        if !self.eat(&Tok::Assign) {
            if event.is_some() {
                return Err(CompileError::new(
                    span,
                    format!("{name} takes a message: {name}=${{...}}"),
                ));
            }
            let prop = mk(ExprKind::Ctor(
                format!("{html}.Prop"),
                vec![mk(ExprKind::Str(name)), mk(ExprKind::Str(String::new()))],
            ));
            return Ok(some(prop));
        }
        if self.eat(&Tok::HoleOpen) {
            let saved = std::mem::replace(&mut self.no_struct, false);
            let value = self.expr();
            self.no_struct = saved;
            let value = value?;
            self.expect(Tok::HoleClose, "'}'")?;
            // An event at its message: a type error is about it.
            let vspan = value.span;
            let at = |kind| Expr { kind, span: vspan };
            return Ok(match event {
                // `fn(s) { ... }`, whose `s` nothing but the event types.
                Some(ev)
                    if ev == "input"
                        && matches!(&value.kind, ExprKind::Lambda { params, .. }
                            if params.iter().any(|p| p.1.is_none())) =>
                {
                    some(at(ExprKind::Ctor(format!("{html}.OnInput"), vec![value])))
                }
                Some(ev) if ev == "input" => {
                    some(at(ExprKind::Call(format!("{html}.on_typed"), vec![value])))
                }
                Some(ev) if ev == "check" => {
                    some(at(ExprKind::Ctor(format!("{html}.OnCheck"), vec![value])))
                }
                Some(ev) if ev == "form" => {
                    some(at(ExprKind::Call(format!("{html}.on_form"), vec![value])))
                }
                Some(ev) if ev == "file" => {
                    some(at(ExprKind::Ctor(format!("{html}.OnFile"), vec![value])))
                }
                // `onkeydown=${fn(e) { ... }}`: what the event says.
                Some(ev)
                    if let Some(of) = event_value(&ev)
                        && matches!(&value.kind, ExprKind::Lambda { params, .. } if params.len() == 1) =>
                {
                    some(at(ExprKind::Call(
                        format!("{html}.{of}"),
                        vec![mk(ExprKind::Str(ev)), value],
                    )))
                }
                // `onkeydown=${html.key("Enter", Add)}`: which key, and its message.
                Some(ev) if ev == "keydown" => some(at(ExprKind::Call(
                    format!("{html}.on_keydown"),
                    vec![value],
                ))),
                Some(ev) => some(at(ExprKind::Ctor(
                    format!("{html}.On"),
                    vec![mk(ExprKind::Str(ev)), value],
                ))),
                None if URL_ATTRS.contains(&name.as_str()) => Expr {
                    span: value.span,
                    kind: ExprKind::Call(
                        format!("{html}.address_of"),
                        vec![mk(ExprKind::Str(name)), value],
                    ),
                },
                // At the value: a type error is about it.
                None if name == "value" => Expr {
                    span: value.span,
                    kind: ExprKind::Call(format!("{html}.value_of"), vec![value]),
                },
                None => Expr {
                    span: value.span,
                    kind: ExprKind::Call(
                        format!("{html}.attr_of"),
                        vec![mk(ExprKind::Str(name)), value],
                    ),
                },
            });
        }
        if event.is_some() {
            return Err(CompileError::new(
                span,
                format!("{name} takes a message: {name}=${{...}}"),
            ));
        }
        let text = self.primary()?;
        // `href="${x}/y"`: what is put in may hold the scheme, so it is
        // checked as `href=${x}` is. One written out is the program's own.
        if URL_ATTRS.contains(&name.as_str()) && !matches!(text.kind, ExprKind::Str(_)) {
            return Ok(Expr {
                span: text.span,
                kind: ExprKind::Call(
                    format!("{html}.address_of"),
                    vec![mk(ExprKind::Str(name)), text],
                ),
            });
        }
        Ok(some(mk(ExprKind::Ctor(
            format!("{html}.Prop"),
            vec![mk(ExprKind::Str(name)), text],
        ))))
    }

    /// Content up to a closing tag or a body's `}`, which it leaves: the parts.
    fn markup_parts(&mut self, html: &str) -> PResult<Vec<Expr>> {
        let mut parts = Vec::new();
        loop {
            let span = self.span();
            let mk = |kind| Expr { kind, span };
            let part = match self.peek().clone() {
                Tok::MarkupClose(_) | Tok::BodyClose => return Ok(parts),
                Tok::Text(text) => {
                    self.bump();
                    let node = mk(ExprKind::Ctor(
                        format!("{html}.Text"),
                        vec![mk(ExprKind::Str(text))],
                    ));
                    mk(ExprKind::List(vec![node]))
                }
                Tok::MarkupOpen(tag) => {
                    let node = self.markup_element()?;
                    if lexer::is_component(&tag) {
                        mk(ExprKind::Call(format!("{html}.nodes"), vec![node]))
                    } else {
                        mk(ExprKind::List(vec![node]))
                    }
                }
                Tok::HoleOpen => {
                    self.bump();
                    let saved = std::mem::replace(&mut self.no_struct, false);
                    let value = self.expr();
                    self.no_struct = saved;
                    let value = value?;
                    self.expect(Tok::HoleClose, "'}'")?;
                    let at = |kind| Expr {
                        kind,
                        span: value.span,
                    };
                    let value = if self.form_text {
                        at(ExprKind::Call(
                            format!("{html}.form_text"),
                            vec![value.clone()],
                        ))
                    } else {
                        value.clone()
                    };
                    at(ExprKind::Call(format!("{html}.nodes"), vec![value]))
                }
                Tok::MarkupIf => {
                    self.bump();
                    self.nested(|p| p.markup_if(html))?
                }
                Tok::MarkupFor => {
                    self.bump();
                    self.nested(|p| p.markup_for(html))?
                }
                Tok::MarkupMatch => {
                    self.bump();
                    self.nested(|p| p.markup_match(html))?
                }
                _ => return Err(self.unexpected("markup")),
            };
            parts.push(part);
        }
    }

    /// `{ content }`: one part, `html.children([...])`.
    fn markup_body(&mut self, html: &str) -> PResult<Expr> {
        let span = self.expect(Tok::BodyOpen, "'{'")?;
        let parts = self.markup_parts(html)?;
        self.expect(Tok::BodyClose, "'}'")?;
        let mk = |kind| Expr { kind, span };
        Ok(mk(ExprKind::Call(
            format!("{html}.children"),
            vec![mk(ExprKind::List(parts))],
        )))
    }

    fn block_of(e: Expr) -> Block {
        Block {
            stmts: Vec::new(),
            span: e.span,
            tail: Some(Box::new(e)),
        }
    }

    /// After `$if` or `else if`: the condition, the body and any `else`.
    fn markup_if(&mut self, html: &str) -> PResult<Expr> {
        let span = self.span();
        let saved = std::mem::replace(&mut self.no_struct, true);
        let cond = self.expr();
        self.no_struct = saved;
        let cond = cond?;
        let then = self.markup_body(html)?;
        let otherwise = if self.eat(&Tok::Else) {
            if self.eat(&Tok::If) {
                self.markup_if(html)?
            } else {
                let body = self.markup_body(html)?;
                Expr {
                    span: body.span,
                    kind: ExprKind::Block(Self::block_of(body)),
                }
            }
        } else {
            Expr {
                span,
                kind: ExprKind::Block(Self::block_of(Expr {
                    span,
                    kind: ExprKind::List(Vec::new()),
                })),
            }
        };
        Ok(Expr {
            span,
            kind: ExprKind::If(
                Box::new(cond),
                Self::block_of(then),
                Some(Box::new(otherwise)),
            ),
        })
    }

    /// After `$for`: `pattern in list [key expr] { content }`, as
    /// `html.each(list, fn(pattern) { ... })`, the body in
    /// `html.keyed(expr, ...)` when there is a key.
    fn markup_for(&mut self, html: &str) -> PResult<Expr> {
        let span = self.span();
        let mut patterns = Vec::new();
        let (name, pspan) = if self.at_param_pattern() {
            self.param_pattern(0, &mut patterns)?
        } else {
            self.binding("a name for each element")?
        };
        self.expect(Tok::In, "`in`")?;
        let saved = std::mem::replace(&mut self.no_struct, true);
        let list = self.expr();
        let key = match list {
            Ok(_) if matches!(self.peek(), Tok::Lower(w) if w == "key") => {
                self.bump();
                Some(self.expr())
            }
            _ => None,
        };
        self.no_struct = saved;
        let list = list?;
        let key = key.transpose()?;
        let body = self.markup_body(html)?;
        let body = Expr {
            span: body.span,
            kind: ExprKind::Block(Self::block_of(body)),
        };
        // At the key: a type error is about it.
        let body = match key {
            Some(key) => Expr {
                span: key.span,
                kind: ExprKind::Call(format!("{html}.keyed"), vec![key, body]),
            },
            None => body,
        };
        let lambda = Expr {
            span,
            kind: ExprKind::Lambda {
                params: vec![(name, None, pspan)],
                ret: None,
                effects: Vec::new(),
                body: Box::new(match_params(body, patterns)?),
            },
        };
        Ok(Expr {
            span,
            kind: ExprKind::Call(format!("{html}.each"), vec![list, lambda]),
        })
    }

    /// After `$match`: the value and its arms, each an element or a body.
    fn markup_match(&mut self, html: &str) -> PResult<Expr> {
        let span = self.span();
        let saved = std::mem::replace(&mut self.no_struct, true);
        let value = self.expr();
        self.no_struct = saved;
        let value = value?;
        self.expect(Tok::LBrace, "'{'")?;
        let saved = std::mem::replace(&mut self.no_struct, false);
        let mut arms = Vec::new();
        self.skip_separators()?;
        while self.peek() != &Tok::RBrace {
            let aspan = self.span();
            let pats = self.alternatives()?;
            let guard = if self.eat(&Tok::If) {
                Some(self.expr()?)
            } else {
                None
            };
            self.expect(Tok::FatArrow, "'=>'")?;
            let body = match self.peek().clone() {
                Tok::MarkupOpen(tag) => {
                    let e = self.markup_element()?;
                    Expr {
                        span: e.span,
                        kind: if lexer::is_component(&tag) {
                            ExprKind::Call(format!("{html}.nodes"), vec![e])
                        } else {
                            ExprKind::List(vec![e])
                        },
                    }
                }
                Tok::BodyOpen => self.markup_body(html)?,
                _ => return Err(self.unexpected("an element or a '{' body")),
            };
            for pat in pats {
                arms.push(Arm {
                    pat,
                    guard: guard.clone(),
                    body: body.clone(),
                    span: aspan,
                });
            }
            if !matches!(self.peek(), Tok::Semi | Tok::Comma | Tok::RBrace) {
                return Err(self.unexpected("',' or a new line"));
            }
            self.skip_separators()?;
        }
        self.bump();
        self.no_struct = saved;
        Ok(Expr {
            span,
            kind: ExprKind::Match(Box::new(value), arms),
        })
    }
}

/// Whether a value of the type `t` is markup, several, or a function that
/// gives some.
fn gives_markup(t: &TypeExpr) -> bool {
    match t {
        TypeExpr::Named(n, args, _) => n == "std/html.Html" || args.iter().any(gives_markup),
        TypeExpr::Fn { ret: Some(r), .. } => gives_markup(r),
        _ => false,
    }
}

/// Why a struct pattern has no `..` for the fields it does not name.
pub const REST_PATTERN: &str = "a struct pattern names every field, so that a field added to the struct is an error here rather than ignored: there is no `..`; name every field, with `f: _` for one left out on purpose";

/// The most elements a tuple may have.
pub const MAX_TUPLE: usize = 6;

/// The prelude enum behind tuples of `n` elements: `(A, B)` is `Tuple2[A, B]`,
/// and `(a, b)` is `Tuple2(a, b)`.
pub(crate) fn tuple_name(n: usize, span: Span) -> PResult<String> {
    if n > MAX_TUPLE {
        return Err(CompileError::new(
            span,
            format!(
                "a tuple has at most {MAX_TUPLE} elements; use a struct, whose fields have names"
            ),
        ));
    }
    Ok(format!("Tuple{n}"))
}

fn binop(tok: &Tok) -> Option<(BinOp, u8)> {
    Some(match tok {
        Tok::OrOr => (BinOp::Or, 0),
        Tok::AndAnd => (BinOp::And, 1),
        Tok::EqEq => (BinOp::Eq, 2),
        Tok::NotEq => (BinOp::Ne, 2),
        Tok::Lt => (BinOp::Lt, 3),
        Tok::Le => (BinOp::Le, 3),
        Tok::Gt => (BinOp::Gt, 3),
        Tok::Ge => (BinOp::Ge, 3),
        Tok::Plus => (BinOp::Add, 4),
        Tok::Minus => (BinOp::Sub, 4),
        Tok::Star => (BinOp::Mul, 5),
        Tok::Slash => (BinOp::Div, 5),
        Tok::Percent => (BinOp::Rem, 5),
        _ => return None,
    })
}

fn describe(tok: &Tok) -> String {
    match tok {
        Tok::Int(n) => format!("integer {n}"),
        Tok::Char(c) => format!("character {:?}", char::from_u32(*c).unwrap_or('?')),
        Tok::Lower(s) | Tok::Upper(s) => format!("'{s}'"),
        Tok::Semi => "end of line (or ';')".to_string(),
        Tok::Eof => "end of file".to_string(),
        Tok::MarkupOpen(n) => format!("<{n}"),
        Tok::AttrName(n) => format!("the attribute {n}"),
        Tok::MarkupClose(n) => format!("</{n}>"),
        Tok::Text(t) => format!("text {t:?}"),
        Tok::TagEnd => "'>'".to_string(),
        Tok::SelfClose => "'/>'".to_string(),
        Tok::HoleOpen => "'${'".to_string(),
        Tok::HoleClose | Tok::BodyClose => "'}'".to_string(),
        Tok::BodyOpen => "'{'".to_string(),
        Tok::MarkupIf => "$if".to_string(),
        Tok::MarkupFor => "$for".to_string(),
        Tok::MarkupMatch => "$match".to_string(),
        Tok::Float(x) => format!("float {x}"),
        Tok::Hole(n) => format!("'?{n}'"),
        Tok::Str(s) => format!("string {s:?}"),
        Tok::StrStart(_) | Tok::StrMid(_) | Tok::StrEnd(_) => "a string".to_string(),
        Tok::TemplateMark => "'t'".to_string(),
        other => match spelling(other) {
            Some(text) => format!("'{text}'"),
            None => format!("{other:?}"),
        },
    }
}

/// How a keyword or punctuation token is written.
fn spelling(tok: &Tok) -> Option<&'static str> {
    Some(match tok {
        Tok::Fn => "fn",
        Tok::Pub => "pub",
        Tok::Let => "let",
        Tok::Var => "var",
        Tok::If => "if",
        Tok::Else => "else",
        Tok::Match => "match",
        Tok::While => "while",
        Tok::Return => "return",
        Tok::With => "with",
        Tok::Requires => "requires",
        Tok::Ensures => "ensures",
        Tok::Invariant => "invariant",
        Tok::Decreases => "decreases",
        Tok::Where => "where",
        Tok::Spawn => "spawn",
        Tok::School => "school",
        Tok::Select => "select",
        Tok::For => "for",
        Tok::Break => "break",
        Tok::Continue => "continue",
        Tok::In => "in",
        Tok::True => "true",
        Tok::False => "false",
        Tok::Struct => "struct",
        Tok::Enum => "enum",
        Tok::Underscore => "_",
        Tok::LParen => "(",
        Tok::RParen => ")",
        Tok::LBrace => "{",
        Tok::RBrace => "}",
        Tok::LBracket => "[",
        Tok::RBracket => "]",
        Tok::Comma => ",",
        Tok::Colon => ":",
        Tok::Dot => ".",
        Tok::DotDot => "..",
        Tok::DotDotEq => "..=",
        Tok::Question => "?",
        Tok::At => "@",
        Tok::Arrow => "->",
        Tok::FatArrow => "=>",
        Tok::Plus => "+",
        Tok::Minus => "-",
        Tok::Star => "*",
        Tok::Slash => "/",
        Tok::Percent => "%",
        Tok::Bang => "!",
        Tok::Assign => "=",
        Tok::AssignOp(BinOp::Add) => "+=",
        Tok::AssignOp(BinOp::Sub) => "-=",
        Tok::AssignOp(BinOp::Mul) => "*=",
        Tok::AssignOp(BinOp::Div) => "/=",
        Tok::AssignOp(BinOp::Rem) => "%=",
        Tok::EqEq => "==",
        Tok::NotEq => "!=",
        Tok::Lt => "<",
        Tok::Le => "<=",
        Tok::Gt => ">",
        Tok::Ge => ">=",
        Tok::AndAnd => "&&",
        Tok::OrOr => "||",
        Tok::Bar => "|",
        Tok::Pipe => "|>",
        _ => return None,
    })
}

/// Adds a literal part to an interpolated string, unless it is empty.
fn push_text(parts: &mut Vec<Expr>, text: String, span: Span) {
    if !text.is_empty() {
        parts.push(Expr {
            kind: ExprKind::Str(text),
            span,
        });
    }
}

/// `x.with(a: 1, b: 2)`, which is `x.?with_a(1).?with_b(2)`, of the methods
/// `derives With` writes (SPEC §4, "Deriving") and only this names: `x` is
/// worked out once, and no value sees another's change, as each reads `x`'s
/// own name. Without `x`, in markup, `?with_a(1)` is `self`'s.
fn fields_changed(of: Option<Expr>, args: Vec<Expr>, span: Span) -> PResult<Expr> {
    if args.is_empty() {
        return Err(CompileError::new(
            span,
            "`with()` changes nothing: name the fields that change, as in `with(n: 1)`",
        ));
    }
    let mut given: Vec<String> = Vec::new();
    let mut e = of;
    for arg in args {
        let at = arg.span;
        let ExprKind::Labelled(field, value) = arg.kind else {
            return Err(CompileError::new(
                at,
                "`with` takes each value by the name of its field, as in `with(n: 1)`",
            ));
        };
        if given.contains(&field) {
            return Err(CompileError::new(at, format!("`{field}:` is given twice")));
        }
        let method = format!("?with_{field}");
        e = Some(Expr {
            kind: match e {
                Some(e) => ExprKind::Method(Box::new(e), method, vec![*value]),
                None => ExprKind::Call(method, vec![*value]),
            },
            span: at,
        });
        given.push(field);
    }
    Ok(e.expect("one field at least"))
}

/// What `xs[i]` calls: `at`, of the types that have elements by number. A
/// program cannot write its name.
pub const INDEXED: &str = "?at";
/// What `xs[i] = v` calls: `set`, of the same types.
pub const ELEMENT_PUT: &str = "?set";
/// Before a field's name, what `p.x = v` calls: a copy of `p` with it changed.
pub const FIELD_PUT: &str = "?put_";

/// A part of a value that an assignment names.
enum PlaceStep {
    Field(String, Span),
    Index(Expr, Span),
}

/// `m.rows[i].n`: the variable `m`, and the way from it to the part.
/// `None` where `e` is not a part of a variable.
fn place_of(e: &Expr) -> Option<(String, Span, Vec<PlaceStep>)> {
    let mut steps = Vec::new();
    let mut e = e;
    loop {
        e = match &e.kind {
            ExprKind::Field(of, f) => {
                steps.push(PlaceStep::Field(f.clone(), e.span));
                of
            }
            ExprKind::Method(of, m, args) if m == INDEXED => {
                steps.push(PlaceStep::Index(args[0].clone(), e.span));
                of
            }
            ExprKind::Var(name) if !steps.is_empty() => {
                steps.reverse();
                return Some((name.clone(), e.span, steps));
            }
            _ => return None,
        };
    }
}

/// `of` with the part at the end of `steps` changed to `rhs`, or to `op` of
/// itself and `rhs`: `m.?put_rows(m.rows.?set(i, m.rows.?at(i).?put_n(rhs)))`.
fn changed_at(of: Expr, steps: &[PlaceStep], op: Option<BinOp>, rhs: Expr, at: Span) -> Expr {
    let Some((step, rest)) = steps.split_first() else {
        return match op {
            None => rhs,
            Some(op) => Expr {
                kind: ExprKind::Binary(op, Box::new(of), Box::new(rhs)),
                span: at,
            },
        };
    };
    let reads = !rest.is_empty() || op.is_some();
    let (span, method, mut args, part) = match step {
        PlaceStep::Field(f, span) => (
            *span,
            format!("{FIELD_PUT}{f}"),
            vec![],
            reads.then(|| ExprKind::Field(Box::new(of.clone()), f.clone())),
        ),
        PlaceStep::Index(i, span) => (
            *span,
            ELEMENT_PUT.to_string(),
            vec![i.clone()],
            reads.then(|| ExprKind::Method(Box::new(of.clone()), INDEXED.into(), vec![i.clone()])),
        ),
    };
    args.push(match part {
        Some(kind) => changed_at(Expr { kind, span }, rest, op, rhs, at),
        None => rhs,
    });
    Expr {
        kind: ExprKind::Method(Box::new(of), method, args),
        span,
    }
}

/// An error where `rhs`, the right side of the assignment that starts with
/// `text`, assigns `name`, whose value the assignment has read.
fn not_assigned_in(rhs: &Expr, name: &str, text: &str) -> PResult<()> {
    let mut assigned = None;
    crate::budget::walk(rhs, &mut |e| {
        if matches!(&e.kind, ExprKind::Assign(n, _) if n == name) {
            let first: &mut Span = assigned.get_or_insert(e.span);
            if (e.span.line, e.span.col) < (first.line, first.col) {
                *first = e.span;
            }
        }
    });
    match assigned {
        None => Ok(()),
        Some(inside) => Err(CompileError::new(
            inside,
            format!(
                "`{name}` is assigned inside `{text} ...`, which has read it already: assign it on a line of its own"
            ),
        )),
    }
}

/// The first name `p` binds, and where.
fn first_binding(p: &Pattern) -> Option<(String, Span)> {
    match &p.kind {
        PatternKind::Bind(n) => Some((n.clone(), p.span)),
        PatternKind::Ctor(_, ps) => ps.iter().find_map(first_binding),
        PatternKind::Labelled(_, p) => first_binding(p),
        PatternKind::Struct(_, fields) => fields.iter().find_map(|(_, p, _)| first_binding(p)),
        PatternKind::Seq(seq) => {
            if let Some(Some(rest)) = &seq.rest {
                return Some((rest.clone(), p.span));
            }
            seq.front.iter().chain(&seq.back).find_map(first_binding)
        }
        PatternKind::Wild
        | PatternKind::Int(_)
        | PatternKind::Char(_)
        | PatternKind::Bool(_)
        | PatternKind::Str(_) => None,
    }
}
