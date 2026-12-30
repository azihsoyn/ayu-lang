//! Reads a TypeScript declaration file: its declarations, by scope. What is
//! not understood is left out, and the scope says so ([`Scope::partial`]).
use std::collections::HashMap;
use std::rc::Rc;

pub type T = Rc<Ty>;

#[derive(Debug)]
pub enum Ty {
    /// `any`, `string`, ...
    Prim(&'static str),
    Str(String),
    Num(String),
    Bool(bool),
    Ref(Vec<String>, Vec<T>),
    TypeOf(Vec<String>),
    Array(T),
    Tuple(Vec<T>),
    Union(Vec<T>),
    Inter(Vec<T>),
    Object(Rc<Body>),
    Fn(Rc<Sig>),
    Index(T, T),
    Keyof(T),
    Cond(T, T, T, T),
    Infer(String),
    Mapped {
        param: String,
        over: T,
        value: T,
        renamed: bool,
    },
    /// The value a declaration makes: its name, and it with its scope.
    Value(String, Vec<(Rc<Decl>, usize)>),
    /// What a class's `new` gives, or an interface with its arguments bound.
    Inst(String, Vec<(Rc<Decl>, usize)>),
    /// A module, as `import * as`.
    Module(usize),
    /// What the module gives by this name, as a program names it.
    Export(String),
    /// What is not read.
    Unread,
}

#[derive(Debug, Default)]
pub struct Body {
    pub props: Vec<(String, T)>,
    pub index: Option<(T, T)>,
    pub calls: Vec<Rc<Sig>>,
    pub news: Vec<Rc<Sig>>,
    pub statics: Vec<(String, T)>,
}

#[derive(Debug, Clone)]
pub struct TParam {
    pub name: String,
    pub bound: Option<T>,
    pub default: Option<T>,
}

#[derive(Debug)]
pub struct Param {
    pub name: String,
    pub optional: bool,
    pub rest: bool,
    pub ty: T,
}

#[derive(Debug)]
pub struct Sig {
    pub tparams: Vec<TParam>,
    pub params: Vec<Param>,
    pub ret: T,
}

#[derive(Debug)]
pub enum Decl {
    /// A class or an interface.
    Class {
        is_class: bool,
        tparams: Vec<TParam>,
        extends: Vec<T>,
        body: Rc<Body>,
    },
    Alias(Vec<TParam>, T),
    Func(Rc<Sig>),
    Const(T),
    Namespace(usize),
    Enum(Vec<String>),
}

#[derive(Debug, Default)]
pub struct Scope {
    pub parent: Option<usize>,
    pub decls: HashMap<String, Vec<Rc<Decl>>>,
    /// A name here: of the module, and its name there (`None`: the module).
    pub imports: HashMap<String, (String, Option<String>)>,
    pub stars: Vec<String>,
    /// `import "./x"`, for what it adds.
    pub loads: Vec<String>,
    /// What `export { a as b }` gives: `b` is `a` here, or of a module.
    pub exports: HashMap<String, (Option<String>, Option<String>)>,
    /// `declare module "./x"`: the module, and the scope of what is added.
    pub adds: Vec<(String, usize)>,
    /// Some of it was not read: a name that is not here may be one of those.
    pub partial: bool,
    /// What others add to the declarations here.
    pub added: HashMap<String, Vec<(Rc<Decl>, usize)>>,
}

#[derive(Debug, Clone, PartialEq)]
enum Tok {
    Id(String),
    Str(String),
    Num(String),
    Template(Option<String>),
    P(&'static str),
    End,
}

struct Lexed {
    tok: Tok,
    line: usize,
    nl: bool,
}

const PUNCT: [&str; 24] = [
    "...", "=>", "?.", "{", "}", "(", ")", "[", "]", "<", ">", ";", ",", ":", "?", "|", "&", "=",
    ".", "-", "+", "*", "@", "#",
];

/// The tokens of `src`, and the lines with something that is none.
fn lex(src: &str) -> (Vec<Lexed>, Vec<usize>) {
    let b = src.as_bytes();
    let (mut i, mut nl, mut missed) = (0, true, Vec::new());
    // (The line `at.0`, which the byte `at.1` is in.)
    let mut at = (1, 0);
    let mut out = Vec::new();
    'next: while i < b.len() {
        let c = b[i];
        if c == b'\n' {
            nl = true;
            i += 1;
        } else if c.is_ascii_whitespace() {
            i += 1;
        } else if src[i..].starts_with('\u{feff}') {
            i += 3;
        } else if src[i..].starts_with("//") {
            i += src[i..].find('\n').unwrap_or(src.len() - i);
        } else if src[i..].starts_with("/*") {
            let end = src[i..].find("*/").map_or(src.len(), |e| i + e + 2);
            nl |= src[i..end].contains('\n');
            i = end;
        } else {
            let start = i;
            at.0 += b[at.1..i].iter().filter(|c| **c == b'\n').count();
            at.1 = i;
            let line = at.0;
            let tok = if c.is_ascii_alphabetic() || c == b'_' || c == b'$' || c >= 0x80 {
                while i < b.len()
                    && (b[i].is_ascii_alphanumeric() || matches!(b[i], b'_' | b'$') || b[i] >= 0x80)
                {
                    i += 1;
                }
                Tok::Id(src[start..i].into())
            } else if c.is_ascii_digit() {
                while i < b.len() && (b[i].is_ascii_alphanumeric() || b[i] == b'.') {
                    i += 1;
                }
                Tok::Num(src[start..i].into())
            } else if c == b'"' || c == b'\'' {
                i += 1;
                let mut s = String::new();
                while i < b.len() && b[i] != c {
                    if b[i] == b'\\' {
                        i += 1;
                    }
                    let Some(ch) = src[i..].chars().next() else {
                        break;
                    };
                    s.push(ch);
                    i += ch.len_utf8();
                }
                i += 1;
                Tok::Str(s)
            } else if c == b'`' {
                i += 1;
                let (mut depth, mut plain) = (0, true);
                while i < b.len() && !(b[i] == b'`' && depth == 0) {
                    if b[i..].starts_with(b"${") {
                        depth += 1;
                        plain = false;
                    } else if b[i] == b'}' && depth > 0 {
                        depth -= 1;
                    }
                    i += 1;
                }
                i += 1;
                Tok::Template(plain.then(|| src[start + 1..(i - 1).min(src.len())].into()))
            } else {
                for p in PUNCT {
                    if src[i..].starts_with(p) {
                        i += p.len();
                        out.push(Lexed {
                            tok: Tok::P(p),
                            line,
                            nl,
                        });
                        nl = false;
                        continue 'next;
                    }
                }
                missed.push(line);
                i += 1;
                continue;
            };
            out.push(Lexed { tok, line, nl });
            nl = false;
        }
    }
    out.push(Lexed {
        tok: Tok::End,
        line: at.0,
        nl: true,
    });
    (out, missed)
}

struct Parser<'a> {
    toks: Vec<Lexed>,
    at: usize,
    scopes: &'a mut Vec<Scope>,
    scope: usize,
    /// How many types the one being read is in.
    nested: usize,
    /// How many namespaces the item being read is in.
    within: usize,
    /// The lines of what was not read.
    missed: Vec<usize>,
}

/// A type in more others than this is not read.
const DEEPEST: usize = 100;

type Res<X> = Result<X, String>;

const PRIMS: [&str; 13] = [
    "any",
    "unknown",
    "string",
    "number",
    "boolean",
    "void",
    "undefined",
    "null",
    "never",
    "object",
    "symbol",
    "bigint",
    "this",
];

fn prim(n: &str) -> Option<T> {
    PRIMS
        .iter()
        .find(|p| **p == n)
        .map(|p| Rc::new(Ty::Prim(p)))
}

/// Reads `src` into scopes of `scopes`; gives the module's.
pub fn read(src: &str, scopes: &mut Vec<Scope>) -> (usize, Vec<usize>) {
    let scope = scopes.len();
    scopes.push(Scope::default());
    let (mut toks, missed) = lex(src);
    // (So that a look at what comes next is always one at a token.)
    for _ in 0..4 {
        toks.push(Lexed {
            tok: Tok::End,
            line: 0,
            nl: true,
        });
    }
    let mut p = Parser {
        toks,
        at: 0,
        scopes,
        scope,
        nested: 0,
        within: 0,
        missed,
    };
    p.scopes[scope].partial = !p.missed.is_empty();
    while p.toks[p.at].tok != Tok::End {
        p.item_or_skip(scope);
    }
    (scope, p.missed)
}

impl Parser<'_> {
    fn is(&self, p: &str) -> bool {
        matches!(&self.toks[self.at].tok, Tok::P(q) if *q == p)
    }
    fn at_is(&self, k: usize, p: &str) -> bool {
        matches!(self.toks.get(self.at + k).map(|t| &t.tok), Some(Tok::P(q)) if *q == p)
    }
    fn eat(&mut self, p: &str) -> bool {
        let yes = self.is(p);
        self.at += usize::from(yes);
        yes
    }
    fn want(&mut self, p: &str) -> Res<()> {
        if self.eat(p) {
            return Ok(());
        }
        Err(format!("wanted `{p}`, found {:?}", self.toks[self.at].tok))
    }
    fn word(&self, w: &str) -> bool {
        matches!(&self.toks[self.at].tok, Tok::Id(n) if n == w)
    }
    fn eat_word(&mut self, w: &str) -> bool {
        let yes = self.word(w);
        self.at += usize::from(yes);
        yes
    }
    fn id(&mut self) -> Res<String> {
        if let Tok::Id(n) = &self.toks[self.at].tok {
            let n = n.clone();
            self.at += 1;
            return Ok(n);
        }
        Err(format!("wanted a name, found {:?}", self.toks[self.at].tok))
    }
    fn string(&mut self) -> Res<String> {
        if let Tok::Str(n) = &self.toks[self.at].tok {
            let n = n.clone();
            self.at += 1;
            return Ok(n);
        }
        Err(format!(
            "wanted a string, found {:?}",
            self.toks[self.at].tok
        ))
    }
    fn declare(&mut self, name: String, d: Decl) {
        let ds = self.scopes[self.scope].decls.entry(name).or_default();
        ds.push(Rc::new(d));
    }

    /// An item of `scope`; one that is not understood is passed over, up to
    /// where the next may start.
    fn item_or_skip(&mut self, scope: usize) {
        let from = self.at;
        self.nested = 0;
        self.within += 1;
        let read = self.within <= DEEPEST && self.item().is_ok();
        self.within -= 1;
        if read && self.at > from {
            return;
        }
        self.scope = scope;
        self.scopes[scope].partial = true;
        self.missed.push(self.toks[self.at].line);
        self.at = from + 1;
        while self.toks[self.at].tok != Tok::End && !self.is("}") {
            let starts = matches!(&self.toks[self.at].tok, Tok::Id(n) if matches!(n.as_str(), "export" | "declare" | "import" | "interface" | "type" | "class" | "function" | "const" | "namespace"));
            if starts && self.toks[self.at].nl {
                return;
            }
            if self.is("{") || self.is("(") || self.is("[") {
                self.skip_balanced();
            } else {
                self.at += 1;
            }
        }
        // (A `}` that closes nothing.)
        if scope == 0 || self.scopes[scope].parent.is_none() {
            self.at += usize::from(self.is("}"));
        }
    }

    fn item(&mut self) -> Res<()> {
        if self.eat(";") {
            return Ok(());
        }
        if self.eat_word("import") {
            return self.import();
        }
        let mut default = false;
        if self.eat_word("export") {
            if self.word("type") && self.at_is(1, "*") {
                self.at += 1;
            }
            // `export import A = B;`
            if self.eat_word("import") {
                let n = self.id()?;
                self.want("=")?;
                let of = self.path()?;
                self.declare(n, Decl::Alias(Vec::new(), Rc::new(Ty::Ref(of, Vec::new()))));
                return Ok(());
            }
            if self.eat("*") {
                let name = if self.eat_word("as") {
                    Some(self.id()?)
                } else {
                    None
                };
                self.eat_word("from");
                let from = self.string()?;
                let s = &mut self.scopes[self.scope];
                match name {
                    Some(n) => drop(s.exports.insert(n, (Some(from), None))),
                    None => s.stars.push(from),
                }
                return Ok(());
            }
            if self.eat("=") {
                let n = self.id()?;
                self.scopes[self.scope]
                    .exports
                    .insert("export=".into(), (None, Some(n)));
                return Ok(());
            }
            if self.eat_word("as") {
                self.eat_word("namespace");
                self.id()?;
                return Ok(());
            }
            let types = self.word("type") && self.at_is(1, "{");
            self.at += usize::from(types);
            if self.eat("{") {
                let names = self.names()?;
                let from = if self.eat_word("from") {
                    Some(self.string()?)
                } else {
                    None
                };
                for (of, to) in names {
                    self.scopes[self.scope]
                        .exports
                        .insert(to, (from.clone(), Some(of)));
                }
                return Ok(());
            }
            default = self.eat_word("default");
            if default && self.at_is(1, ";") {
                let n = self.id()?;
                self.scopes[self.scope]
                    .exports
                    .insert("default".into(), (None, Some(n)));
                return Ok(());
            }
        }
        self.eat_word("declare");
        self.eat_word("abstract");
        let name = self.decl()?;
        if default {
            self.scopes[self.scope]
                .exports
                .insert("default".into(), (None, Some(name)));
        }
        Ok(())
    }

    /// `a, b as c }`: the name there and the name here.
    fn names(&mut self) -> Res<Vec<(String, String)>> {
        let mut out = Vec::new();
        while !self.eat("}") {
            if self.word("type") && !self.at_is(1, ",") && !self.at_is(1, "}") {
                self.at += 1;
            }
            let of = self.id()?;
            let to = if self.eat_word("as") {
                self.id()?
            } else {
                of.clone()
            };
            out.push((of, to));
            self.eat(",");
        }
        Ok(out)
    }

    fn import(&mut self) -> Res<()> {
        if let Tok::Str(from) = self.toks[self.at].tok.clone() {
            self.at += 1;
            self.scopes[self.scope].loads.push(from);
            return Ok(());
        }
        if self.word("type") && !matches!(&self.toks[self.at + 1].tok, Tok::Id(f) if f == "from") {
            self.at += 1;
        }
        let mut found = Vec::new();
        loop {
            if self.eat("{") {
                found.extend(self.names()?.into_iter().map(|(of, to)| (to, Some(of))));
            } else if self.eat("*") {
                self.eat_word("as");
                found.push((self.id()?, None));
            } else {
                let n = self.id()?;
                if self.eat("=") {
                    // `import a = require("b")`, `import a = B.c`.
                    self.id()?;
                    while self.eat(".") {
                        self.id()?;
                    }
                    if self.eat("(") {
                        found.push((n, None));
                        let from = self.string()?;
                        self.want(")")?;
                        for (to, of) in found {
                            self.scopes[self.scope]
                                .imports
                                .insert(to, (from.clone(), of));
                        }
                    }
                    return Ok(());
                }
                found.push((n, Some("default".into())));
            }
            if !self.eat(",") {
                break;
            }
        }
        self.eat_word("from");
        let from = self.string()?;
        for (to, of) in found {
            self.scopes[self.scope]
                .imports
                .insert(to, (from.clone(), of));
        }
        Ok(())
    }

    fn decl(&mut self) -> Res<String> {
        let w = self.id()?;
        match w.as_str() {
            "interface" | "class" => {
                let is_class = w == "class";
                let name = if self.is("{") || self.word("extends") {
                    "default".into()
                } else {
                    self.id()?
                };
                let tparams = self.tparams()?;
                let mut extends = Vec::new();
                if self.eat_word("extends") {
                    loop {
                        extends.push(self.postfix()?);
                        if !self.eat(",") {
                            break;
                        }
                    }
                }
                if self.eat_word("implements") {
                    loop {
                        self.postfix()?;
                        if !self.eat(",") {
                            break;
                        }
                    }
                }
                self.want("{")?;
                let body = Rc::new(self.body()?);
                self.declare(
                    name.clone(),
                    Decl::Class {
                        is_class,
                        tparams,
                        extends,
                        body,
                    },
                );
                Ok(name)
            }
            "type" => {
                let name = self.id()?;
                let tparams = self.tparams()?;
                self.want("=")?;
                let t = self.ty()?;
                self.declare(name.clone(), Decl::Alias(tparams, t));
                Ok(name)
            }
            "function" => {
                let name = if self.is("(") {
                    "default".into()
                } else {
                    self.id()?
                };
                let s = self.sig()?;
                self.declare(name.clone(), Decl::Func(s));
                Ok(name)
            }
            "const" | "let" | "var" if !self.word("enum") => loop {
                let name = self.id()?;
                let t = if self.eat(":") {
                    self.ty()?
                } else {
                    Rc::new(Ty::Unread)
                };
                if self.eat("=") {
                    self.ty()?;
                }
                self.declare(name.clone(), Decl::Const(t));
                if !self.eat(",") {
                    return Ok(name);
                }
            },
            "enum" | "const" => {
                self.eat_word("enum");
                let name = self.id()?;
                self.want("{")?;
                let mut names = Vec::new();
                while !self.eat("}") {
                    names.push(match self.toks[self.at].tok.clone() {
                        Tok::Id(n) | Tok::Str(n) => n,
                        t => return Err(format!("{t:?} in an enum")),
                    });
                    self.at += 1;
                    while !self.is(",") && !self.is("}") && self.toks[self.at].tok != Tok::End {
                        self.at += 1;
                    }
                    self.eat(",");
                }
                self.declare(name.clone(), Decl::Enum(names));
                Ok(name)
            }
            "namespace" | "module" | "global" => {
                let within = self.scope;
                let mut name = String::new();
                if let Tok::Str(of) = self.toks[self.at].tok.clone() {
                    self.at += 1;
                    if of.starts_with('.') {
                        let inner = self.scopes.len();
                        self.scopes.push(Scope {
                            parent: Some(within),
                            ..Scope::default()
                        });
                        self.scopes[within].adds.push((of, inner));
                        self.scope = inner;
                    }
                } else if w != "global" {
                    name = self.id()?;
                    let inner = self.scopes.len();
                    self.scopes.push(Scope {
                        parent: Some(within),
                        ..Scope::default()
                    });
                    self.declare(name.clone(), Decl::Namespace(inner));
                    self.scope = inner;
                    while self.eat(".") {
                        let n = self.id()?;
                        let next = self.scopes.len();
                        self.scopes.push(Scope {
                            parent: Some(self.scope),
                            ..Scope::default()
                        });
                        self.declare(n, Decl::Namespace(next));
                        self.scope = next;
                    }
                }
                self.want("{")?;
                let here = self.scope;
                while !self.eat("}") {
                    if self.toks[self.at].tok == Tok::End {
                        self.scopes[here].partial = true;
                        break;
                    }
                    self.item_or_skip(here);
                }
                self.scope = within;
                Ok(name)
            }
            // `export default x;`
            _ => Ok(w),
        }
    }

    fn tparams(&mut self) -> Res<Vec<TParam>> {
        let mut out = Vec::new();
        if self.eat("<") {
            while !self.eat(">") {
                while (self.word("const") || self.word("in") || self.word("out"))
                    && matches!(self.toks[self.at + 1].tok, Tok::Id(_))
                {
                    self.at += 1;
                }
                let name = self.id()?;
                let bound = if self.eat_word("extends") {
                    Some(self.ty()?)
                } else {
                    None
                };
                let default = if self.eat("=") {
                    Some(self.ty()?)
                } else {
                    None
                };
                out.push(TParam {
                    name,
                    bound,
                    default,
                });
                self.eat(",");
            }
        }
        Ok(out)
    }

    /// `<T>(a: A): R`.
    fn sig(&mut self) -> Res<Rc<Sig>> {
        let tparams = self.tparams()?;
        let params = self.params()?;
        let ret = if self.eat(":") {
            self.ret()?
        } else {
            Rc::new(Ty::Prim("any"))
        };
        Ok(Rc::new(Sig {
            tparams,
            params,
            ret,
        }))
    }

    /// What a function gives: `x is T` and `asserts x` too.
    fn ret(&mut self) -> Res<T> {
        if self.word("asserts")
            && matches!(self.toks[self.at + 1].tok, Tok::Id(_))
            && !self.toks[self.at + 1].nl
        {
            self.at += 2;
            if self.eat_word("is") {
                self.ty()?;
            }
            return Ok(Rc::new(Ty::Prim("void")));
        }
        if matches!(self.toks[self.at].tok, Tok::Id(_))
            && matches!(&self.toks[self.at + 1].tok, Tok::Id(n) if n == "is")
            && !self.toks[self.at + 1].nl
        {
            self.at += 2;
            self.ty()?;
            return Ok(Rc::new(Ty::Prim("boolean")));
        }
        self.ty()
    }

    fn skip_balanced(&mut self) {
        let mut depth = 0;
        loop {
            if self.is("{") || self.is("[") || self.is("(") {
                depth += 1;
            } else if self.is("}") || self.is("]") || self.is(")") {
                depth -= 1;
            }
            self.at += 1;
            if depth <= 0 || self.toks[self.at].tok == Tok::End {
                return;
            }
        }
    }

    fn params(&mut self) -> Res<Vec<Param>> {
        self.want("(")?;
        let mut out = Vec::new();
        while !self.eat(")") {
            let rest = self.eat("...");
            while matches!(&self.toks[self.at].tok, Tok::Id(n) if matches!(n.as_str(), "public" | "private" | "protected" | "readonly"))
                && matches!(self.toks[self.at + 1].tok, Tok::Id(_))
            {
                self.at += 1;
            }
            let name = if self.is("{") || self.is("[") {
                self.skip_balanced();
                "_".into()
            } else {
                self.id()?
            };
            let optional = self.eat("?");
            let ty = if self.eat(":") {
                self.ty()?
            } else {
                Rc::new(Ty::Prim("any"))
            };
            if name != "this" {
                out.push(Param {
                    name,
                    optional,
                    rest,
                    ty,
                });
            }
            self.eat(",");
        }
        Ok(out)
    }

    /// The members, after `{`.
    fn body(&mut self) -> Res<Body> {
        let mut b = Body::default();
        while !self.eat("}") {
            if self.eat(";") || self.eat(",") {
                continue;
            }
            let (mut is_static, mut hidden, mut accessor) = (false, false, None);
            while let Tok::Id(n) = &self.toks[self.at].tok {
                let next = &self.toks[self.at + 1];
                let named = matches!(
                    next.tok,
                    Tok::Id(_) | Tok::Str(_) | Tok::Num(_) | Tok::P("[" | "#")
                );
                if !named || next.nl {
                    break;
                }
                match n.as_str() {
                    "static" => is_static = true,
                    "private" | "protected" => hidden = true,
                    "get" => accessor = Some(true),
                    "set" => accessor = Some(false),
                    "readonly" | "public" | "abstract" | "declare" | "override" | "async"
                    | "accessor" => {}
                    _ => break,
                }
                self.at += 1;
            }
            if self.eat("-") || self.eat("+") {
                self.eat_word("readonly");
            }
            if self.eat("#") {
                self.id()?;
                if self.eat(":") {
                    self.ty()?;
                }
                continue;
            }
            if self.is("(") || self.is("<") {
                b.calls.push(self.sig()?);
                continue;
            }
            if self.word("new") && (self.at_is(1, "(") || self.at_is(1, "<")) {
                self.at += 1;
                b.news.push(self.sig()?);
                continue;
            }
            if self.word("constructor") && self.at_is(1, "(") {
                self.at += 1;
                let s = self.sig()?;
                if !hidden {
                    b.news.push(s);
                }
                continue;
            }
            let name = match self.toks[self.at].tok.clone() {
                Tok::Id(n) | Tok::Str(n) | Tok::Num(n) => {
                    self.at += 1;
                    n
                }
                Tok::P("[") => {
                    // `[key: string]: T`, or a name worked out.
                    if self.at_is(2, ":") {
                        self.at += 1;
                        self.id()?;
                        self.want(":")?;
                        let k = self.ty()?;
                        self.want("]")?;
                        self.want(":")?;
                        let v = self.ty()?;
                        b.index = Some((k, v));
                        continue;
                    }
                    self.skip_balanced();
                    hidden = true;
                    String::new()
                }
                t => return Err(format!("{t:?} in a body")),
            };
            self.eat("?");
            let ty = if self.is("(") || self.is("<") {
                let s = self.sig()?;
                match accessor {
                    Some(true) => s.ret.clone(),
                    Some(false) => s
                        .params
                        .first()
                        .map_or(Rc::new(Ty::Unread), |p| p.ty.clone()),
                    None => Rc::new(Ty::Fn(s)),
                }
            } else if self.eat(":") {
                self.ty()?
            } else {
                if self.eat("=") {
                    self.ty()?;
                }
                Rc::new(Ty::Prim("any"))
            };
            if !hidden {
                if is_static {
                    b.statics.push((name, ty))
                } else {
                    b.props.push((name, ty))
                }
            }
        }
        Ok(b)
    }

    fn ty(&mut self) -> Res<T> {
        self.deeper(Self::whole_ty)
    }

    fn deeper(&mut self, read: fn(&mut Self) -> Res<T>) -> Res<T> {
        if self.nested >= DEEPEST {
            return Err("a type in too many others".into());
        }
        self.nested += 1;
        let t = read(self);
        self.nested -= 1;
        t
    }

    fn whole_ty(&mut self) -> Res<T> {
        let t = self.union()?;
        if self.word("extends") && !self.toks[self.at].nl {
            self.at += 1;
            let of = self.union()?;
            self.want("?")?;
            let yes = self.ty()?;
            self.want(":")?;
            let no = self.ty()?;
            return Ok(Rc::new(Ty::Cond(t, of, yes, no)));
        }
        Ok(t)
    }

    fn union(&mut self) -> Res<T> {
        self.eat("|");
        let mut ts = vec![self.inter()?];
        while self.eat("|") {
            ts.push(self.inter()?);
        }
        Ok(if ts.len() == 1 {
            ts.remove(0)
        } else {
            Rc::new(Ty::Union(ts))
        })
    }

    fn inter(&mut self) -> Res<T> {
        self.eat("&");
        let mut ts = vec![self.prefix()?];
        while self.eat("&") {
            ts.push(self.prefix()?);
        }
        Ok(if ts.len() == 1 {
            ts.remove(0)
        } else {
            Rc::new(Ty::Inter(ts))
        })
    }

    fn prefix(&mut self) -> Res<T> {
        let starts =
            |t: &Tok| !matches!(t, Tok::P(p) if !matches!(*p, "{" | "(" | "[")) && *t != Tok::End;
        if starts(&self.toks[self.at + 1].tok) && !self.toks[self.at + 1].nl {
            if self.eat_word("keyof") {
                return Ok(Rc::new(Ty::Keyof(self.deeper(Self::prefix)?)));
            }
            if self.eat_word("readonly") || self.eat_word("unique") {
                return self.deeper(Self::prefix);
            }
            if self.eat_word("infer") {
                let n = self.id()?;
                if self.word("extends") {
                    let from = self.at;
                    self.at += 1;
                    if self.union().is_err() || self.is("?") {
                        self.at = from;
                    }
                }
                return Ok(Rc::new(Ty::Infer(n)));
            }
        }
        self.postfix()
    }

    fn postfix(&mut self) -> Res<T> {
        let mut t = self.primary()?;
        let mut around = self.nested;
        while self.is("[") && !self.toks[self.at].nl {
            around += 1;
            if around > DEEPEST {
                return Err("a type in too many others".into());
            }
            self.at += 1;
            if self.eat("]") {
                t = Rc::new(Ty::Array(t));
            } else {
                let k = self.ty()?;
                self.want("]")?;
                t = Rc::new(Ty::Index(t, k));
            }
        }
        Ok(t)
    }

    fn path(&mut self) -> Res<Vec<String>> {
        let mut path = vec![self.id()?];
        while self.eat(".") {
            path.push(self.id()?);
        }
        Ok(path)
    }

    fn args(&mut self) -> Res<Vec<T>> {
        let mut out = Vec::new();
        if self.is("<") && !self.toks[self.at].nl {
            self.at += 1;
            while !self.eat(">") {
                out.push(self.ty()?);
                self.eat(",");
            }
        }
        Ok(out)
    }

    fn function(&mut self) -> Res<Rc<Sig>> {
        let tparams = self.tparams()?;
        let params = self.params()?;
        self.want("=>")?;
        let ret = self.ret()?;
        Ok(Rc::new(Sig {
            tparams,
            params,
            ret,
        }))
    }

    fn primary(&mut self) -> Res<T> {
        let mk = |t| Ok(Rc::new(t));
        match self.toks[self.at].tok.clone() {
            Tok::Str(s) => {
                self.at += 1;
                mk(Ty::Str(s))
            }
            Tok::Template(s) => {
                self.at += 1;
                mk(s.map_or(Ty::Unread, Ty::Str))
            }
            Tok::Num(n) => {
                self.at += 1;
                mk(Ty::Num(n))
            }
            Tok::P("-") => {
                self.at += 2;
                mk(Ty::Prim("number"))
            }
            Tok::P("<") => mk(Ty::Fn(self.function()?)),
            Tok::P("(") => {
                let from = self.at;
                self.skip_balanced();
                let is_fn = self.is("=>");
                self.at = from;
                if is_fn {
                    return mk(Ty::Fn(self.function()?));
                }
                self.at += 1;
                let t = self.ty()?;
                self.want(")")?;
                Ok(t)
            }
            Tok::P("[") => {
                self.at += 1;
                let mut ts = Vec::new();
                while !self.eat("]") {
                    let rest = self.eat("...");
                    if matches!(self.toks[self.at].tok, Tok::Id(_))
                        && (self.at_is(1, ":") || self.at_is(1, "?") && self.at_is(2, ":"))
                    {
                        self.at += 1;
                        self.eat("?");
                        self.eat(":");
                    }
                    let t = self.ty()?;
                    self.eat("?");
                    ts.push(if rest { Rc::new(Ty::Unread) } else { t });
                    self.eat(",");
                }
                mk(Ty::Tuple(ts))
            }
            Tok::P("{") => {
                self.at += 1;
                self.mapped_or_object()
            }
            Tok::Id(n) => {
                if n == "new"
                    || n == "abstract"
                        && matches!(&self.toks[self.at + 1].tok, Tok::Id(w) if w == "new")
                {
                    self.at += if n == "new" { 1 } else { 2 };
                    let s = self.function()?;
                    return mk(Ty::Object(Rc::new(Body {
                        news: vec![s],
                        ..Body::default()
                    })));
                }
                if n == "typeof" {
                    self.at += 1;
                    if self.word("import") {
                        self.primary()?;
                        return mk(Ty::Unread);
                    }
                    let p = self.path()?;
                    self.args()?;
                    return mk(Ty::TypeOf(p));
                }
                if n == "import" && self.at_is(1, "(") {
                    self.at += 1;
                    self.skip_balanced();
                    while self.eat(".") {
                        self.id()?;
                    }
                    self.args()?;
                    return mk(Ty::Unread);
                }
                if n == "true" || n == "false" {
                    self.at += 1;
                    return mk(Ty::Bool(n == "true"));
                }
                if let Some(p) = prim(&n) {
                    self.at += 1;
                    return Ok(p);
                }
                let path = self.path()?;
                let args = self.args()?;
                mk(Ty::Ref(path, args))
            }
            t => Err(format!("{t:?} is no type")),
        }
    }

    fn mapped_or_object(&mut self) -> Res<T> {
        let from = self.at;
        let _ = self.eat("-") || self.eat("+");
        self.eat_word("readonly");
        if self.is("[") && matches!(&self.toks[self.at + 2].tok, Tok::Id(n) if n == "in") {
            self.at += 1;
            let param = self.id()?;
            self.at += 1;
            let over = self.ty()?;
            let renamed = self.eat_word("as");
            if renamed {
                self.ty()?;
            }
            self.want("]")?;
            let _ = self.eat("-") || self.eat("+");
            self.eat("?");
            let value = if self.eat(":") {
                self.ty()?
            } else {
                Rc::new(Ty::Prim("any"))
            };
            self.eat(";");
            self.want("}")?;
            return Ok(Rc::new(Ty::Mapped {
                param,
                over,
                value,
                renamed,
            }));
        }
        self.at = from;
        Ok(Rc::new(Ty::Object(Rc::new(self.body()?))))
    }
}

#[cfg(test)]
mod tests {
    use super::{Decl, read};

    const FILES: [&str; 2] = [
        include_str!("../../tests/data/js/types/plot.d.ts"),
        include_str!("../../tests/data/js/types/series.d.ts"),
    ];

    #[test]
    fn a_whole_file_is_read_whole() {
        for f in FILES {
            assert_eq!(read(f, &mut Vec::new()).1, [0; 0]);
        }
    }

    /// A file that stops in the middle, or has a hole: as far as it goes.
    #[test]
    fn a_file_cut_anywhere_is_read_to_its_end() {
        for f in FILES {
            for at in 0..f.len() {
                read(&f[..at], &mut Vec::new());
                read(
                    &format!("{}{}", &f[..at], &f[(at + 9).min(f.len())..]),
                    &mut Vec::new(),
                );
            }
        }
    }

    /// The stack that runs out on deep input, as of many JSON parsers.
    #[test]
    fn a_type_in_a_hundred_thousand_others_does_not_end_the_stack() {
        for s in [
            "(", "<", "{", "[", "a: ", "keyof ", "() => ", "`${", "{ a: ",
        ] {
            let deep = format!("type A = {}", s.repeat(100_000));
            read(&deep, &mut Vec::new());
        }
        read(&"namespace a { ".repeat(100_000), &mut Vec::new());
        read(
            &format!("type A = a{};", "[]".repeat(100_000)),
            &mut Vec::new(),
        );
    }

    #[test]
    fn what_comes_after_something_odd_is_still_read() {
        let mut scopes = Vec::new();
        let src = "export class A {}\nexport ~~ odd ( [ ;\nexport class B { b: string }\n";
        let (m, missed) = read(src, &mut scopes);
        assert_eq!(missed.first(), Some(&2), "{missed:?}");
        assert!(scopes[m].partial);
        assert!(matches!(&*scopes[m].decls["A"][0], Decl::Class { .. }));
    }
}
