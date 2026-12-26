//! `ayu why`: why a value in a recorded run is what it is (SPEC §12.8).
//!
//! A recording (`crate::replay`) holds what came into the program from
//! outside, and a replay is deterministic. So nothing about values is
//! recorded up front: `ayu why` compiles the program again with
//! instrumentation, replays the recording on it, and asks the log that the
//! instrumentation wrote.
//!
//! **The instrumentation.** With [`crate::codegen::Options::why`], codegen
//! calls the observe-only imports of the module [`MODULE`]:
//!
//! - `enter(site)` when a function of the program starts, then `val(site,
//!   v)` for each parameter, and `exit()` when it returns;
//! - `val(site, v)` after each binding (`let`, an assignment, a pattern's
//!   variable, a compiler temporary), for the value a function returns,
//!   for the condition of an `if` or a `while` and the scrutinee of a
//!   `match`, and for what `print` prints;
//! - `mark(site)` after each argument of a call of a program function, after
//!   a call of the standard library or a builtin (a capability call such as
//!   `env_var` or `read_file` is one of these), at the end of a branch, and
//!   after a statement that calls something but binds nothing;
//! - `chan(site, channel)` while a `send` or a `recv` holds the channel's
//!   lock, so the order the host sees is the order of the channel; and
//!   `chan(site, task)` once a `spawn` has stored its arguments, and when
//!   the task starts, so the spawned function's parameters take them.
//!
//! Every site is described in the custom section [`SECTION`]: its kind, its
//! function and place, the variable it binds, the type of its value, and the
//! variables its expression reads. A value's dependencies are worked out by
//! the host from that: the last binding of each variable read, in the same
//! call; the results of the calls made since the last binding (a call
//! returns into its caller's list of pending results); and the condition of
//! the innermost branch the binding is in (control dependence), and of an
//! `if` or `match` whose value it is. Only the program's own functions are
//! instrumented: a function of the prelude or a standard package is one
//! step, which depends on its arguments.
//!
//! The imports take integers and return nothing, as `ayu:trace` does; a
//! module that has them is only ever built by `ayu why`.

use std::cell::RefCell;
use std::collections::{HashMap, HashSet, VecDeque};
use std::sync::Mutex;

use crate::typeck::{AdtDef, AdtKind, ENUM_HEADER, TExpr, TExprKind, TPat};
use crate::types::{Ty, TyKind, Types};

/// The import module of the instrumentation.
pub const MODULE: &str = "ayu:why";
/// The custom section that describes the sites and the shapes of values.
pub const SECTION: &str = "ayu:why";

/// What a site is.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    /// The entry of a function.
    Fn,
    /// A parameter, bound when the function starts.
    Param,
    /// A variable bound or assigned (or a compiler temporary).
    Bind,
    /// The value a function returns.
    Ret,
    /// The condition of an `if` or `while`, or the scrutinee of a `match`.
    /// `mark` on it ends the branch.
    Branch,
    /// An argument of a call of a program function.
    Arg,
    /// A call of the standard library, a builtin or an `extern` function.
    Call,
    /// A statement that called something and bound nothing: what its calls
    /// returned flows nowhere.
    Clear,
    /// What `print` prints.
    Out,
    /// A value sent on a channel.
    Send,
    /// A value received from a channel.
    Recv,
    /// A `spawn`, once its arguments are in the task: `chan(site, task)`.
    Spawn,
    /// A spawned task starts running its function: `chan(site, task)`.
    Start,
}

impl Kind {
    const ALL: [Kind; 13] = [
        Kind::Fn,
        Kind::Param,
        Kind::Bind,
        Kind::Ret,
        Kind::Branch,
        Kind::Arg,
        Kind::Call,
        Kind::Clear,
        Kind::Out,
        Kind::Send,
        Kind::Recv,
        Kind::Spawn,
        Kind::Start,
    ];

    fn word(self) -> &'static str {
        match self {
            Kind::Fn => "fn",
            Kind::Param => "param",
            Kind::Bind => "bind",
            Kind::Ret => "ret",
            Kind::Branch => "branch",
            Kind::Arg => "arg",
            Kind::Call => "call",
            Kind::Clear => "clear",
            Kind::Out => "out",
            Kind::Send => "send",
            Kind::Recv => "recv",
            Kind::Spawn => "spawn",
            Kind::Start => "start",
        }
    }
}

/// One instrumented place in the program. Site `n` (from 1) is the `n`-th
/// of the module's list.
#[derive(Debug, Clone, PartialEq)]
pub struct Site {
    pub kind: Kind,
    /// The function the site is in.
    pub func: String,
    pub file: u32,
    pub line: usize,
    pub col: usize,
    /// `Bind` and `Param`: the variable, empty for a compiler temporary.
    /// `Call`: the function called. `Branch`: `if`, `while` or `match`.
    /// `Fn`: `closure` for a closure's body.
    pub name: String,
    /// The variables (locals of the function) the expression reads.
    pub reads: Vec<u32>,
    /// The shape of the value (see [`Shape`]); 0 for none.
    pub shape: u32,
    /// `Bind` and `Param`: the local bound. `Arg` and `Fn`: the function's
    /// index in the program.
    pub a: u32,
    /// `Param` and `Arg`: the position of the argument. `Fn`: how many
    /// parameters the function has.
    pub b: u32,
    /// `Call`: the capabilities of the function called (`Env`, `Fs`), empty
    /// for a pure one.
    pub text: String,
}

/// How to show a value of a type, read from the program's memory.
#[derive(Debug, Clone, PartialEq)]
pub enum Shape {
    /// `()`, or no value.
    None,
    Int,
    Float,
    Bool,
    Char,
    Str,
    /// `Secret[T]` and `PII[T]`: always `***`.
    Secret,
    /// Shown as its type's name only (a function, a task, a channel).
    Opaque(String),
    Struct(String, Vec<(String, u32)>),
    /// Each variant's name, and its fields: their shapes and where they are.
    Enum(String, Vec<(String, Vec<(u32, u32)>)>),
    Array(u32),
    Bytes,
}

// ------------------------------------------------------------------ codegen

/// What codegen collects while it instruments a module: the sites and the
/// shapes of their values.
pub struct Gen<'a> {
    sites: RefCell<Vec<Site>>,
    shapes: RefCell<Vec<Shape>>,
    by_ty: RefCell<HashMap<Ty, u32>>,
    types: RefCell<Types>,
    adts: &'a [AdtDef],
}

impl<'a> Gen<'a> {
    pub fn new(types: &Types, adts: &'a [AdtDef]) -> Gen<'a> {
        Gen {
            sites: RefCell::default(),
            shapes: RefCell::new(vec![Shape::None]),
            by_ty: RefCell::default(),
            types: RefCell::new(types.clone()),
            adts,
        }
    }

    /// Adds a site; returns its id.
    pub fn site(&self, site: Site) -> u32 {
        let mut sites = self.sites.borrow_mut();
        sites.push(site);
        sites.len() as u32
    }

    /// The shape of values of `ty`.
    pub fn shape(&self, ty: Ty) -> u32 {
        if let Some(&id) = self.by_ty.borrow().get(&ty) {
            return id;
        }
        let kind = self.types.borrow().kind(ty).clone();
        let simple = match &kind {
            TyKind::Int => Some(Shape::Int),
            TyKind::Float | TyKind::Float32 => Some(Shape::Float),
            TyKind::Bool => Some(Shape::Bool),
            TyKind::Char => Some(Shape::Char),
            TyKind::Str => Some(Shape::Str),
            TyKind::Unit | TyKind::Never => Some(Shape::None),
            TyKind::Fn(..) => Some(Shape::Opaque("fn".into())),
            TyKind::Param(_) | TyKind::Var(_) | TyKind::Eff(_) => Some(Shape::Opaque("_".into())),
            TyKind::Adt(a, _) => {
                let def = &self.adts[*a];
                let name = def.name.trim_start_matches("prelude:");
                match &def.kind {
                    _ if name == "Secret" || name == "PII" => Some(Shape::Secret),
                    AdtKind::Array if ty == Types::BYTES => Some(Shape::Bytes),
                    AdtKind::Task | AdtKind::Chan | AdtKind::Handle => {
                        Some(Shape::Opaque(name.to_string()))
                    }
                    _ => None,
                }
            }
        };
        // The id first, so a recursive type (a list) refers to itself.
        let id = {
            let mut shapes = self.shapes.borrow_mut();
            shapes.push(simple.clone().unwrap_or(Shape::None));
            (shapes.len() - 1) as u32
        };
        self.by_ty.borrow_mut().insert(ty, id);
        if simple.is_some() {
            return id;
        }
        let TyKind::Adt(a, args) = kind else {
            unreachable!("only an ADT needs its parts")
        };
        let def = &self.adts[a];
        let name = def.name.trim_start_matches("prelude:").to_string();
        let sub = |t: Ty| {
            let t = self.types.borrow_mut().subst(t, &args);
            self.shape(t)
        };
        let shape = match &def.kind {
            AdtKind::Struct { fields } => Shape::Struct(
                name,
                fields.iter().map(|(n, t)| (n.clone(), sub(*t))).collect(),
            ),
            AdtKind::Enum { variants } => Shape::Enum(
                name,
                variants
                    .iter()
                    .map(|v| {
                        let name = v.name.trim_start_matches(crate::PRELUDE_PREFIX).to_string();
                        let tys: Vec<Ty> = v
                            .fields
                            .iter()
                            .map(|t| self.types.borrow_mut().subst(*t, &args))
                            .collect();
                        let at = |i| {
                            let types = self.types.borrow();
                            let fields = tys.iter().copied();
                            crate::layout::place(&types, ty, ENUM_HEADER, fields, i)
                        };
                        let fields = tys.iter().enumerate();
                        (name, fields.map(|(i, t)| (self.shape(*t), at(i))).collect())
                    })
                    .collect(),
            ),
            AdtKind::Array => Shape::Array(args.first().map_or(0, |t| sub(*t))),
            AdtKind::Task | AdtKind::Chan | AdtKind::Handle => unreachable!("simple"),
        };
        self.shapes.borrow_mut()[id as usize] = shape;
        id
    }

    /// The contents of the custom section.
    pub fn encode(&self) -> String {
        encode(&self.sites.borrow(), &self.shapes.borrow())
    }
}

/// How a call of a function of the standard library is shown: a method of
/// a built-in type as the method (`option_unwrap_or[Int]` is
/// `.unwrap_or`), without type arguments.
pub fn callee_name(name: &str) -> String {
    let base = name.split('[').next().unwrap_or(name);
    const RECEIVERS: [&str; 9] = [
        "int", "float", "char", "string", "array", "bytes", "list", "option", "result",
    ];
    match base.split_once('_') {
        Some((recv, method)) if RECEIVERS.contains(&recv) => format!(".{method}"),
        _ => base.to_string(),
    }
}

fn or_dash(s: &str) -> &str {
    if s.is_empty() { "-" } else { s }
}

fn undash(s: &str) -> String {
    if s == "-" {
        String::new()
    } else {
        s.to_string()
    }
}

/// The custom section's text: a line per shape (`T`), then one per site
/// (`S`), with tab-separated fields.
pub fn encode(sites: &[Site], shapes: &[Shape]) -> String {
    let mut out = String::new();
    let ids = |xs: &[u32]| xs.iter().map(u32::to_string).collect::<Vec<_>>().join(",");
    let clean = |s: &str| s.replace([' ', '\t', '\n'], "");
    // In a shape, names are separated by spaces, `:` and `,`.
    let word = |s: &str| s.replace([' ', '\t', '\n', ':', ','], "");
    for shape in shapes {
        let desc = match shape {
            Shape::None => "none".to_string(),
            Shape::Int => "int".to_string(),
            Shape::Float => "float".to_string(),
            Shape::Bool => "bool".to_string(),
            Shape::Char => "char".to_string(),
            Shape::Str => "str".to_string(),
            Shape::Secret => "secret".to_string(),
            Shape::Bytes => "bytes".to_string(),
            Shape::Opaque(n) => format!("opaque {}", clean(n)),
            Shape::Array(e) => format!("array {e}"),
            Shape::Struct(n, fields) => {
                let mut s = format!("struct {}", word(n));
                for (f, t) in fields {
                    s.push_str(&format!(" {}:{t}", word(f)));
                }
                s
            }
            Shape::Enum(n, variants) => {
                let mut s = format!("enum {}", word(n));
                for (v, ts) in variants {
                    s.push(' ');
                    s.push_str(&word(v));
                    if !ts.is_empty() {
                        s.push(':');
                        let field = |(t, at): &(u32, u32)| format!("{t}@{at}");
                        s.push_str(&ts.iter().map(field).collect::<Vec<_>>().join(","));
                    }
                }
                s
            }
        };
        out.push_str(&format!("T\t{desc}\n"));
    }
    for s in sites {
        out.push_str(&format!(
            "S\t{}\t{}\t{}\t{}\t{}\t{}\t{}\t{}\t{}\t{}\t{}\n",
            s.kind.word(),
            or_dash(&clean(&s.func)),
            s.file,
            s.line,
            s.col,
            or_dash(&clean(&s.name)),
            or_dash(&ids(&s.reads)),
            s.shape,
            s.a,
            s.b,
            or_dash(&clean(&s.text)),
        ));
    }
    out
}

/// Reads the custom section's text back.
pub fn decode(text: &str) -> Option<(Vec<Site>, Vec<Shape>)> {
    let ids = |s: &str| -> Option<Vec<u32>> {
        if s == "-" || s.is_empty() {
            return Some(Vec::new());
        }
        s.split(',').map(|x| x.parse().ok()).collect()
    };
    let mut sites = Vec::new();
    let mut shapes = Vec::new();
    for line in text.lines() {
        let f: Vec<&str> = line.split('\t').collect();
        match f.first().copied() {
            Some("T") => {
                let mut w = f.get(1)?.split(' ');
                let shape = match w.next()? {
                    "none" => Shape::None,
                    "int" => Shape::Int,
                    "float" => Shape::Float,
                    "bool" => Shape::Bool,
                    "char" => Shape::Char,
                    "str" => Shape::Str,
                    "secret" => Shape::Secret,
                    "bytes" => Shape::Bytes,
                    "opaque" => Shape::Opaque(w.next()?.to_string()),
                    "array" => Shape::Array(w.next()?.parse().ok()?),
                    "struct" => {
                        let name = w.next()?.to_string();
                        let fields = w
                            .map(|p| {
                                let (n, t) = p.split_once(':')?;
                                Some((n.to_string(), t.parse().ok()?))
                            })
                            .collect::<Option<Vec<_>>>()?;
                        Shape::Struct(name, fields)
                    }
                    "enum" => {
                        let name = w.next()?.to_string();
                        let variants = w
                            .map(|p| match p.split_once(':') {
                                Some((n, ts)) => {
                                    let field = |x: &str| {
                                        let (t, at) = x.split_once('@')?;
                                        Some((t.parse().ok()?, at.parse().ok()?))
                                    };
                                    let fields = ts.split(',').map(field);
                                    Some((n.to_string(), fields.collect::<Option<_>>()?))
                                }
                                None => Some((p.to_string(), Vec::new())),
                            })
                            .collect::<Option<Vec<_>>>()?;
                        Shape::Enum(name, variants)
                    }
                    _ => return None,
                };
                shapes.push(shape);
            }
            Some("S") if f.len() == 12 => sites.push(Site {
                kind: *Kind::ALL.iter().find(|k| k.word() == f[1])?,
                func: undash(f[2]),
                file: f[3].parse().ok()?,
                line: f[4].parse().ok()?,
                col: f[5].parse().ok()?,
                name: undash(f[6]),
                reads: ids(f[7])?,
                shape: f[8].parse().ok()?,
                a: f[9].parse().ok()?,
                b: f[10].parse().ok()?,
                text: undash(f[11]),
            }),
            _ => return None,
        }
    }
    Some((sites, shapes))
}

/// The sites and shapes of an instrumented module, if it is one.
pub fn from_module(wasm: &[u8]) -> Option<(Vec<Site>, Vec<Shape>)> {
    for payload in wasmparser::Parser::new(0).parse_all(wasm) {
        if let Ok(wasmparser::Payload::CustomSection(c)) = payload
            && c.name() == SECTION
        {
            return decode(&String::from_utf8_lossy(c.data()));
        }
    }
    None
}

/// The variables whose values flow into the value of `e`: every variable it
/// reads, except in the statements of its blocks (what those bind is
/// recorded where they bind it) and in loops (which have no value).
pub fn reads(e: &TExpr) -> Vec<u32> {
    fn walk(e: &TExpr, out: &mut Vec<u32>) {
        match &e.kind {
            TExprKind::Local(i) | TExprKind::Move(i) => out.push(*i),
            TExprKind::SetLocal(..) | TExprKind::While(..) | TExprKind::ForChan { .. } => {}
            TExprKind::Block(_, tail) => {
                if let Some(t) = tail {
                    walk(t, out);
                }
            }
            TExprKind::Match { local, .. } => {
                out.push(*local);
                for c in children(e) {
                    walk(c, out);
                }
            }
            _ => {
                for c in children(e) {
                    walk(c, out);
                }
            }
        }
    }
    let mut out = Vec::new();
    walk(e, &mut out);
    out.sort_unstable();
    out.dedup();
    out
}

/// Whether evaluating `e` calls a function, or receives or joins.
pub fn calls(e: &TExpr) -> bool {
    matches!(
        e.kind,
        TExprKind::Call(..)
            | TExprKind::CallClosure { .. }
            | TExprKind::Recv { .. }
            | TExprKind::Join { .. }
    ) || children(e).into_iter().any(calls)
}

/// The variables a pattern binds.
pub fn pattern_binds(p: &TPat, out: &mut Vec<u32>) {
    match p {
        TPat::Bind(l) => out.push(*l),
        TPat::Ctor { fields, .. } => {
            for (sub, _) in fields {
                pattern_binds(sub, out);
            }
        }
        _ => {}
    }
}

/// The expressions directly inside `e`.
fn children(e: &TExpr) -> Vec<&TExpr> {
    use TExprKind as K;
    match &e.kind {
        K::Int(_)
        | K::Float(_)
        | K::Char(_)
        | K::Bool(_)
        | K::Unit
        | K::Local(_)
        | K::Move(_)
        | K::Str(_)
        | K::Break
        | K::Continue
        | K::Hole(_)
        | K::Unreachable
        | K::CaseValue
        | K::Cancelled(_)
        | K::DebugOutput
        | K::Mutant(_)
        | K::HashSeed
        | K::LogLevel
        | K::TzData => Vec::new(),
        K::Num(_, xs)
        | K::StrOp(_, xs)
        | K::ArrayOp(_, xs, _)
        | K::Call(_, xs)
        | K::Bench(_, xs)
        | K::Mock(_, xs) => xs.iter().collect(),
        K::Alloc { fields, .. } | K::List { items: fields, .. } => fields.iter().collect(),
        K::Spawn { args, .. } => args.iter().collect(),
        K::MakeClosure { captures, .. } => captures.iter().collect(),
        K::SetLocal(_, x)
        | K::Unary(_, x)
        | K::ToStr(x)
        | K::StrLen(x)
        | K::TaskSettle(x)
        | K::TaskFailure(x)
        | K::Load { obj: x, .. }
        | K::Close { chan: x, .. }
        | K::ChanNew { capacity: x, .. }
        | K::Recv { chan: x, .. }
        | K::School {
            body: x,
            deadline: None,
            ..
        }
        | K::Join { task: x, .. }
        | K::Cancel { task: x, .. } => vec![x],
        K::Binary(_, l, r) | K::While(l, r) => vec![l, r],
        K::School {
            body,
            deadline: Some(d),
            ..
        } => vec![&d.at, body],
        K::ForChan { chan, body, .. } => vec![chan, body],
        K::Send { chan, value, .. } => vec![chan, value],
        K::Block(stmts, tail) => stmts.iter().chain(tail.as_deref()).collect(),
        K::If(c, t, els) => [&**c, &**t].into_iter().chain(els.as_deref()).collect(),
        K::Match { scrut, arms, .. } => std::iter::once(&**scrut)
            .chain(arms.iter().flat_map(|a| a.guard.iter().chain([&a.body])))
            .collect(),
        K::Return(v) | K::CaseRun { value: v, .. } => v.as_deref().into_iter().collect(),
        K::CallClosure { callee, args, .. } => std::iter::once(&**callee).chain(args).collect(),
        K::Select {
            arms,
            default,
            cancelled,
            ..
        } => arms
            .iter()
            .flat_map(|a| [&a.chan, &a.body])
            .chain(cancelled.as_deref())
            .chain(default.as_deref())
            .collect(),
        K::Assert { cond, values, .. } => std::iter::once(&**cond).chain(values).collect(),
    }
}

// --------------------------------------------------------------------- host

/// What happened at a site once in the run.
#[derive(Debug, Clone)]
pub struct Event {
    /// The site's id (from 1).
    pub site: u32,
    /// The thread, named as in recordings (`0`, `0.1`).
    pub thread: String,
    pub value: Option<String>,
    /// The events whose values went into this one.
    pub deps: Vec<usize>,
    /// The condition of the innermost branch it happened in.
    pub control: Option<usize>,
    /// A parameter whose argument is not known: the function was called by
    /// a closure call, the standard library or the host.
    pub unfollowed: bool,
}

/// The log the instrumentation writes, shared by the threads of a run.
#[derive(Debug)]
pub struct Log {
    pub sites: Vec<Site>,
    pub shapes: Vec<Shape>,
    events: Mutex<Vec<Event>>,
    /// The sends a channel holds, by its address: the events, oldest first.
    chans: Mutex<HashMap<u32, VecDeque<usize>>>,
    /// The arguments of tasks spawned and not started yet, by the task.
    spawns: Mutex<HashMap<u32, Args>>,
}

/// Arguments evaluated for calls not made yet: (function, position, what
/// the argument depends on).
type Args = Vec<(u32, u32, Vec<usize>)>;

/// One thread's calls in progress.
#[derive(Debug, Default)]
pub struct Thread {
    frames: Vec<Frame>,
}

#[derive(Debug, Default)]
struct Frame {
    /// The last binding of each local.
    last: HashMap<u32, usize>,
    /// Results of calls made since the last binding.
    pending: Vec<usize>,
    /// Arguments evaluated for calls not made yet.
    args: Args,
    /// What each parameter's argument depended on, if the caller said.
    params: Vec<Vec<usize>>,
    /// The branches the code is in, innermost last: (site, event).
    control: Vec<(u32, usize)>,
    /// The return value, once known.
    ret: Option<usize>,
}

impl Frame {
    /// What a value of `site` depends on: the variables it reads, and the
    /// results pending (which it takes).
    fn data(&mut self, site: &Site) -> Vec<usize> {
        let mut deps: Vec<usize> = site
            .reads
            .iter()
            .filter_map(|l| self.last.get(l).copied())
            .collect();
        deps.append(&mut self.pending);
        deps.sort_unstable();
        deps.dedup();
        deps
    }

    /// Leaves the branch of `site` if the code is in it, and those inside it.
    /// Returns the branch's event.
    fn leave(&mut self, site: u32) -> Option<usize> {
        let i = self.control.iter().rposition(|(s, _)| *s == site)?;
        let event = self.control[i].1;
        self.control.truncate(i);
        Some(event)
    }

    fn control(&self) -> Option<usize> {
        self.control.last().map(|(_, e)| *e)
    }
}

impl Log {
    pub fn new(sites: Vec<Site>, shapes: Vec<Shape>) -> Log {
        Log {
            sites,
            shapes,
            events: Mutex::default(),
            chans: Mutex::default(),
            spawns: Mutex::default(),
        }
    }

    /// The log for an instrumented module, if it is one.
    pub fn for_module(wasm: &[u8]) -> Option<Log> {
        let (sites, shapes) = from_module(wasm)?;
        Some(Log::new(sites, shapes))
    }

    fn site(&self, id: u32) -> Option<&Site> {
        self.sites.get((id as usize).checked_sub(1)?)
    }

    /// The events so far, in the order they happened.
    pub fn events(&self) -> Vec<Event> {
        self.events.lock().unwrap().clone()
    }

    fn push(&self, event: Event) -> usize {
        let mut events = self.events.lock().unwrap();
        events.push(event);
        events.len() - 1
    }

    fn frame(t: &mut Thread) -> &mut Frame {
        if t.frames.is_empty() {
            t.frames.push(Frame::default());
        }
        t.frames.last_mut().expect("a frame")
    }

    /// The text of a value of site `id`, `raw` as the module passed it.
    /// `read(addr, len)` reads the program's memory.
    pub fn render(&self, id: u32, raw: i64, read: &dyn Fn(u32, u32) -> Option<Vec<u8>>) -> String {
        let shape = self.site(id).map_or(0, |s| s.shape);
        render(&self.shapes, shape, raw, read)
    }

    /// `enter(site)`: a function starts. Its parameters take what the
    /// caller's last arguments for it depended on.
    pub fn enter(&self, t: &mut Thread, id: u32) {
        let Some(site) = self.site(id) else { return };
        let mut frame = Frame::default();
        if site.name != "closure"
            && let Some(caller) = t.frames.last_mut()
        {
            let n = site.b as usize;
            let len = caller.args.len();
            if n > 0
                && len >= n
                && caller.args[len - n..]
                    .iter()
                    .enumerate()
                    .all(|(k, (f, pos, _))| *f == site.a && *pos as usize == k)
            {
                frame.params = caller.args.drain(len - n..).map(|(_, _, d)| d).collect();
            }
        }
        t.frames.push(frame);
    }

    /// `val(site, v)`: a value at a site, as text.
    pub fn value(&self, t: &mut Thread, thread: &str, id: u32, value: String) {
        let Some(site) = self.site(id) else { return };
        let f = Self::frame(t);
        let event = |deps, control, unfollowed| Event {
            site: id,
            thread: thread.to_string(),
            value: Some(value),
            deps,
            control,
            unfollowed,
        };
        match site.kind {
            Kind::Param => {
                let deps = f.params.get(site.b as usize).cloned();
                let unfollowed = deps.is_none();
                let e = self.push(event(deps.unwrap_or_default(), None, unfollowed));
                f.last.insert(site.a, e);
            }
            Kind::Bind => {
                let deps = f.data(site);
                let e = self.push(event(deps, f.control(), false));
                f.last.insert(site.a, e);
                f.args.clear();
            }
            Kind::Ret => {
                let deps = f.data(site);
                f.ret = Some(self.push(event(deps, f.control(), false)));
            }
            Kind::Branch => {
                f.leave(id);
                let deps = f.data(site);
                let e = self.push(event(deps, f.control(), false));
                f.control.push((id, e));
            }
            Kind::Out => {
                let deps = f.data(site);
                self.push(event(deps, f.control(), false));
            }
            _ => {}
        }
    }

    /// `mark(site)`: an argument, a call of the standard library, the end
    /// of a branch, or a statement whose results flow nowhere.
    pub fn mark(&self, t: &mut Thread, thread: &str, id: u32) {
        let Some(site) = self.site(id) else { return };
        let f = Self::frame(t);
        match site.kind {
            Kind::Arg => {
                let deps = f.data(site);
                f.args.push((site.a, site.b, deps));
            }
            Kind::Call => {
                let deps = f.data(site);
                let e = self.push(Event {
                    site: id,
                    thread: thread.to_string(),
                    value: None,
                    deps,
                    control: f.control(),
                    unfollowed: false,
                });
                f.pending.push(e);
            }
            // The end of a branch. An `if` or `match` with a value: the
            // value depends on the condition, as a result does.
            Kind::Branch => {
                if let Some(e) = f.leave(id)
                    && site.b == 1
                {
                    f.pending.push(e);
                }
            }
            Kind::Clear => {
                f.pending.clear();
                f.args.clear();
            }
            _ => {}
        }
    }

    /// `chan(site, channel)`: a send or a receive, made while the thread
    /// holds the channel's lock. A receive depends on the send it takes.
    /// Also `chan(site, task)` for a `spawn` and for the start of the task:
    /// the parameters of the function the task runs take its arguments.
    pub fn chan(&self, t: &mut Thread, thread: &str, id: u32, chan: u32) {
        let Some(site) = self.site(id) else { return };
        match site.kind {
            Kind::Spawn => {
                let args = std::mem::take(&mut Self::frame(t).args);
                self.spawns.lock().unwrap().insert(chan, args);
                return;
            }
            Kind::Start => {
                // The task's arguments, as if a caller had evaluated them.
                let args = self.spawns.lock().unwrap().remove(&chan);
                t.frames.push(Frame {
                    args: args.unwrap_or_default(),
                    ..Frame::default()
                });
                return;
            }
            _ => {}
        }
        let f = Self::frame(t);
        let mut chans = self.chans.lock().unwrap();
        match site.kind {
            Kind::Send => {
                let deps = f.data(site);
                let e = self.push(Event {
                    site: id,
                    thread: thread.to_string(),
                    value: None,
                    deps,
                    control: f.control(),
                    unfollowed: false,
                });
                chans.entry(chan).or_default().push_back(e);
            }
            Kind::Recv => {
                let sent = chans.get_mut(&chan).and_then(VecDeque::pop_front);
                let e = self.push(Event {
                    site: id,
                    thread: thread.to_string(),
                    value: None,
                    deps: sent.into_iter().collect(),
                    control: f.control(),
                    unfollowed: false,
                });
                f.pending.push(e);
            }
            _ => {}
        }
    }

    /// `exit()`: a function returns; its result is pending in the caller.
    pub fn exit(&self, t: &mut Thread) {
        if let Some(f) = t.frames.pop()
            && let (Some(r), Some(caller)) = (f.ret, t.frames.last_mut())
        {
            caller.pending.push(r);
        }
    }
}

/// How much of a value is shown, at most.
const SHOW_CHARS: usize = 120;
/// How many elements of a list or array are shown.
const SHOW_ELEMS: usize = 8;
/// How deeply nested values are shown.
const SHOW_DEPTH: usize = 4;

/// The text of a value of `shape`; `raw` is the value as the module passes
/// it (a pointer, for anything on the heap). A secret is `***`.
pub fn render(
    shapes: &[Shape],
    shape: u32,
    raw: i64,
    read: &dyn Fn(u32, u32) -> Option<Vec<u8>>,
) -> String {
    let mut out = String::new();
    show(shapes, shape, raw, read, 0, &mut out);
    if out.chars().count() > SHOW_CHARS {
        out = out.chars().take(SHOW_CHARS).collect::<String>() + "…";
    }
    out
}

fn show(
    shapes: &[Shape],
    shape: u32,
    raw: i64,
    read: &dyn Fn(u32, u32) -> Option<Vec<u8>>,
    depth: usize,
    out: &mut String,
) {
    use std::fmt::Write as _;
    let i32_at = |addr: u32| -> Option<u32> {
        let b = read(addr, 4)?;
        Some(u32::from_le_bytes(b.try_into().ok()?))
    };
    // A field in its 8-byte slot, as the module would pass it.
    let slot = |addr: u32, shape: u32| -> Option<i64> {
        let b = read(addr, 8)?;
        let v = i64::from_le_bytes(b.try_into().ok()?);
        Some(match shapes.get(shape as usize) {
            Some(Shape::Int | Shape::Float) => v,
            _ => i64::from(v as u32),
        })
    };
    let ptr = raw as u32;
    if out.len() > SHOW_CHARS {
        return;
    }
    match shapes.get(shape as usize).unwrap_or(&Shape::None) {
        Shape::None => out.push_str("()"),
        Shape::Int => {
            let _ = write!(out, "{raw}");
        }
        Shape::Float => {
            let _ = write!(out, "{:?}", f64::from_bits(raw as u64));
        }
        Shape::Bool => out.push_str(if raw != 0 { "true" } else { "false" }),
        Shape::Char => match char::from_u32(raw as u32) {
            Some(c) => {
                let _ = write!(out, "{c:?}");
            }
            None => out.push('?'),
        },
        Shape::Str => {
            let text = i32_at(ptr)
                .and_then(|len| read(ptr + 4, len.min(1 << 16)))
                .map(|b| String::from_utf8_lossy(&b).into_owned());
            match text {
                Some(t) => {
                    let _ = write!(out, "{t:?}");
                }
                None => out.push('?'),
            }
        }
        Shape::Secret => out.push_str("***"),
        Shape::Opaque(name) => {
            let _ = write!(out, "<{name}>");
        }
        Shape::Bytes => match i32_at(ptr) {
            Some(n) => {
                let _ = write!(out, "<Bytes, {n} bytes>");
            }
            None => out.push('?'),
        },
        _ if depth >= SHOW_DEPTH => out.push('…'),
        Shape::Array(elem) => {
            let Some(len) = i32_at(ptr) else {
                out.push('?');
                return;
            };
            out.push('[');
            for i in 0..len.min(SHOW_ELEMS as u32) {
                if i > 0 {
                    out.push_str(", ");
                }
                match slot(ptr + 8 + 8 * i, *elem) {
                    Some(v) => show(shapes, *elem, v, read, depth + 1, out),
                    None => out.push('?'),
                }
            }
            if len as usize > SHOW_ELEMS {
                out.push_str(", …");
            }
            out.push(']');
        }
        Shape::Struct(name, fields) => {
            let _ = write!(out, "{name} {{ ");
            for (i, (f, t)) in fields.iter().enumerate() {
                if i > 0 {
                    out.push_str(", ");
                }
                let _ = write!(out, "{f}: ");
                match slot(ptr + 8 * i as u32, *t) {
                    Some(v) => show(shapes, *t, v, read, depth + 1, out),
                    None => out.push('?'),
                }
            }
            out.push_str(" }");
        }
        Shape::Enum(name, variants) => {
            // A list: its elements, in brackets.
            if name == "List" && variants.len() == 2 {
                out.push('[');
                let mut at = ptr;
                for n in 0.. {
                    let Some(tag) = i32_at(at) else { break };
                    let Some((_, fields)) = variants.get(tag as usize) else {
                        break;
                    };
                    if fields.len() != 2 {
                        break;
                    }
                    if n == SHOW_ELEMS {
                        out.push_str(", …");
                        break;
                    }
                    if n > 0 {
                        out.push_str(", ");
                    }
                    let [(item, first), (rest, next)] = [fields[0], fields[1]];
                    match slot(at + first, item) {
                        Some(v) => show(shapes, item, v, read, depth + 1, out),
                        None => out.push('?'),
                    }
                    match slot(at + next, rest) {
                        Some(next) => at = next as u32,
                        None => break,
                    }
                }
                out.push(']');
                return;
            }
            let Some((variant, fields)) = i32_at(ptr).and_then(|t| variants.get(t as usize)) else {
                out.push('?');
                return;
            };
            let tuple = name.starts_with("Tuple");
            if !tuple {
                out.push_str(variant);
            }
            if fields.is_empty() {
                return;
            }
            out.push('(');
            for (i, (t, at)) in fields.iter().enumerate() {
                if i > 0 {
                    out.push_str(", ");
                }
                match slot(ptr + at, *t) {
                    Some(v) => show(shapes, *t, v, read, depth + 1, out),
                    None => out.push('?'),
                }
            }
            out.push(')');
        }
    }
}

// ---------------------------------------------------------------- answering

/// A node of the answer: an event, and those that went into it.
#[derive(Debug, Clone)]
pub struct Node {
    pub event: usize,
    pub site: Site,
    pub value: Option<String>,
    pub thread: String,
    /// A condition this node's parent ran under, rather than a value that
    /// went into it.
    pub control: bool,
    /// Shown, with what went into it, earlier in the tree.
    pub repeat: bool,
    /// What went into it is deeper than the limit.
    pub cut: bool,
    /// A parameter whose argument is not known.
    pub unfollowed: bool,
    /// For `Out`: which output it is, from 1.
    pub output: usize,
    pub children: Vec<Node>,
    /// Children left out, past [`MAX_CHILDREN`].
    pub more: usize,
}

/// The most children shown under one node (a call of `map` depends on
/// every call of its closure).
pub const MAX_CHILDREN: usize = 12;

/// What to explain.
pub enum Target {
    /// The value of `name` bound at `line` of `file`: the `nth` time (from
    /// 1), or the last.
    Var {
        file: u32,
        line: usize,
        name: String,
        nth: Option<usize>,
    },
    /// The `n`-th thing the program printed, from 1.
    Output(usize),
}

/// The event `target` names, which of how many it is, or why there is none.
pub fn find(
    sites: &[Site],
    events: &[Event],
    target: &Target,
) -> Result<(usize, usize, usize), String> {
    match target {
        Target::Output(n) => {
            let outs: Vec<usize> = (0..events.len())
                .filter(|&e| sites[events[e].site as usize - 1].kind == Kind::Out)
                .collect();
            match outs.get(n.wrapping_sub(1)) {
                Some(&e) => Ok((e, *n, outs.len())),
                None if outs.is_empty() => Err("the program printed nothing in this run".into()),
                None => Err(format!(
                    "the program printed {} line(s) in this run; --output takes 1 to {}",
                    outs.len(),
                    outs.len()
                )),
            }
        }
        Target::Var {
            file,
            line,
            name,
            nth,
        } => {
            let binds = |s: &Site| matches!(s.kind, Kind::Bind | Kind::Param) && !s.name.is_empty();
            let here: Vec<u32> = (1..=sites.len() as u32)
                .filter(|&id| {
                    let s = &sites[id as usize - 1];
                    binds(s) && s.file == *file && s.line == *line && s.name == *name
                })
                .collect();
            if here.is_empty() {
                let mut on_line: Vec<&str> = sites
                    .iter()
                    .filter(|s| binds(s) && s.file == *file && s.line == *line)
                    .map(|s| s.name.as_str())
                    .collect();
                on_line.sort_unstable();
                on_line.dedup();
                if !on_line.is_empty() {
                    return Err(format!(
                        "`{name}` is not bound on line {line}; bound there: {}",
                        on_line.join(", ")
                    ));
                }
                let mut lines: Vec<usize> = sites
                    .iter()
                    .filter(|s| binds(s) && s.file == *file && s.name == *name)
                    .map(|s| s.line)
                    .collect();
                lines.sort_unstable();
                lines.dedup();
                return Err(if lines.is_empty() {
                    format!(
                        "nothing is bound on line {line}, and no variable `{name}` is bound in this file"
                    )
                } else {
                    let lines: Vec<String> = lines.iter().map(usize::to_string).collect();
                    format!(
                        "nothing is bound on line {line}; `{name}` is bound on line(s) {}",
                        lines.join(", ")
                    )
                });
            }
            let hits: Vec<usize> = (0..events.len())
                .filter(|&e| here.contains(&events[e].site))
                .collect();
            if hits.is_empty() {
                return Err(format!(
                    "`{name}` on line {line} was never bound in this run: the line did not run"
                ));
            }
            let n = nth.unwrap_or(hits.len());
            match hits.get(n.wrapping_sub(1)) {
                Some(&e) => Ok((e, n, hits.len())),
                None => Err(format!(
                    "`{name}` on line {line} was bound {} time(s) in this run; --nth takes 1 to {}",
                    hits.len(),
                    hits.len()
                )),
            }
        }
    }
}

/// The tree of what went into event `root`, `depth` levels deep. A
/// compiler temporary is left out, with what went into it in its place,
/// and an event shown once with its causes is not expanded again. So is a
/// branch the compiler wrote (`s.to_int()` is an `if`), which `sources`
/// tell: the source at its place does not start with its keyword.
pub fn tree(
    sites: &[Site],
    events: &[Event],
    root: usize,
    depth: usize,
    sources: &Sources,
) -> Node {
    let written: HashSet<u32> = (1..=sites.len() as u32)
        .filter(|&id| {
            let s = &sites[id as usize - 1];
            let Some(text) = sources
                .lines
                .get(s.file as usize)
                .and_then(|l| l.get(s.line.wrapping_sub(1)))
                .and_then(|l| l.get(s.col.saturating_sub(1)..))
            else {
                return false;
            };
            match s.name.as_str() {
                "while" => text.starts_with("while") || text.starts_with("for"),
                keyword => text.starts_with(keyword),
            }
        })
        .collect();
    let outputs: HashMap<usize, usize> = (0..events.len())
        .filter(|&e| sites[events[e].site as usize - 1].kind == Kind::Out)
        .enumerate()
        .map(|(i, e)| (e, i + 1))
        .collect();
    let mut b = Builder {
        sites,
        events,
        outputs,
        written,
        expanded: HashSet::new(),
    };
    b.node(root, false, depth, &[])
}

struct Builder<'a> {
    sites: &'a [Site],
    events: &'a [Event],
    outputs: HashMap<usize, usize>,
    /// The branches written in the source.
    written: HashSet<u32>,
    expanded: HashSet<usize>,
}

impl Builder<'_> {
    fn site(&self, e: usize) -> &Site {
        &self.sites[self.events[e].site as usize - 1]
    }

    /// A compiler temporary: shown as what went into it. (A parameter
    /// without a name whose argument is not known is shown, to say so.)
    fn hidden(&self, e: usize) -> bool {
        let s = self.site(e);
        match s.kind {
            Kind::Bind | Kind::Param => s.name.is_empty() && !self.events[e].unfollowed,
            Kind::Branch => !self.written.contains(&self.events[e].site),
            _ => false,
        }
    }

    /// What went into `e`, with temporaries replaced by what went into them:
    /// (event, is a condition). The conditions a temporary was bound under
    /// are left out: they are those of the code around it (a loop's counter).
    fn causes(&self, e: usize) -> Vec<(usize, bool)> {
        /// How many temporaries are looked through, at most (a loop's
        /// counter is a chain of them, one per iteration).
        const LIMIT: usize = 10_000;
        let mut out: Vec<(usize, bool)> = Vec::new();
        let mut seen = HashSet::new();
        let mut stack: Vec<(usize, bool)> = Vec::new();
        let push = |stack: &mut Vec<(usize, bool)>, e: usize, control: bool, own: bool| {
            let (deps, cond) = self.direct(e);
            if own {
                stack.extend(cond.map(|c| (c, true)));
            }
            stack.extend(deps.iter().rev().map(|d| (*d, control)));
        };
        push(&mut stack, e, false, true);
        let mut looked = 0;
        while let Some((d, control)) = stack.pop() {
            if !seen.insert(d) {
                continue;
            }
            if self.hidden(d) {
                // A condition the compiler wrote says nothing.
                looked += 1;
                if looked < LIMIT && !control {
                    push(&mut stack, d, control, false);
                }
            } else {
                out.push((d, control));
            }
        }
        out
    }

    /// What went into `e` directly, leaving out a temporary that also went
    /// into another of them (a `match`'s scrutinee, which the variable a
    /// pattern bound from it already shows), and a `match` whose scrutinee
    /// a variable its pattern bound already shows.
    fn direct(&self, e: usize) -> (Vec<usize>, Option<usize>) {
        let ev = &self.events[e];
        let covered: HashSet<usize> = ev
            .deps
            .iter()
            .flat_map(|d| self.events[*d].deps.iter().copied())
            .collect();
        // The values among them, and what went into those.
        let branch = |d: usize| self.site(d).kind == Kind::Branch;
        let shown: HashSet<usize> = ev
            .deps
            .iter()
            .filter(|d| !self.hidden(**d) && !branch(**d))
            .flat_map(|d| std::iter::once(*d).chain(self.events[*d].deps.iter().copied()))
            .collect();
        let deps = ev
            .deps
            .iter()
            .copied()
            .filter(|d| !(self.hidden(*d) && covered.contains(d)))
            // An `if` or `match` whose value this is, on values shown anyway.
            .filter(|d| !(branch(*d) && self.events[*d].deps.iter().all(|x| shown.contains(x))))
            .collect();
        let control = ev.control.filter(|c| {
            let cond = &self.events[*c];
            let site = &self.sites[cond.site as usize - 1];
            !(site.name == "match"
                && cond
                    .deps
                    .iter()
                    .all(|x| ev.deps.contains(x) || covered.contains(x)))
        });
        (deps, control)
    }

    fn node(&mut self, e: usize, control: bool, depth: usize, above: &[usize]) -> Node {
        let ev = &self.events[e];
        let mut node = Node {
            event: e,
            site: self.site(e).clone(),
            value: ev.value.clone(),
            thread: ev.thread.clone(),
            control,
            repeat: false,
            cut: false,
            unfollowed: ev.unfollowed,
            output: self.outputs.get(&e).copied().unwrap_or(0),
            children: Vec::new(),
            more: 0,
        };
        // Conditions the nodes above already show are not repeated.
        let causes: Vec<(usize, bool)> = self
            .causes(e)
            .into_iter()
            .filter(|(c, is_control)| !(*is_control && above.contains(c)))
            .collect();
        if causes.is_empty() {
            return node;
        }
        if self.expanded.contains(&e) {
            node.repeat = true;
            return node;
        }
        if depth == 0 {
            node.cut = true;
            return node;
        }
        self.expanded.insert(e);
        let mut above = above.to_vec();
        above.extend(ev.control);
        for (i, (c, is_control)) in causes.iter().enumerate() {
            if i == MAX_CHILDREN {
                node.more = causes.len() - MAX_CHILDREN;
                break;
            }
            let child = self.node(*c, *is_control, depth - 1, &above);
            node.children.push(child);
        }
        node
    }
}

/// Where the answer's sites are: each file's name and lines.
pub struct Sources {
    pub names: Vec<String>,
    pub lines: Vec<Vec<String>>,
}

impl Sources {
    fn name(&self, file: u32) -> &str {
        self.names.get(file as usize).map_or("?", String::as_str)
    }

    /// The source line, trimmed and shortened.
    fn line(&self, file: u32, line: usize) -> String {
        let text = self
            .lines
            .get(file as usize)
            .and_then(|l| l.get(line.wrapping_sub(1)))
            .map_or("", |l| l.trim());
        if text.chars().count() > 60 {
            text.chars().take(59).collect::<String>() + "…"
        } else {
            text.to_string()
        }
    }
}

/// The words for a node: what it is, then a note.
fn label(n: &Node) -> String {
    let value = n.value.as_deref().unwrap_or("?");
    let s = &n.site;
    // A branch is a condition another node ran under, or that chose its value.
    let mut text = match s.kind {
        Kind::Bind => format!("{} = {value}", s.name),
        Kind::Param if s.name.is_empty() => format!("argument {} of {} = {value}", s.b + 1, s.func),
        Kind::Param => format!("{} = {value}  (parameter of {})", s.name, s.func),
        Kind::Ret => format!("{} returned {value}", s.func),
        Kind::Call if s.text.is_empty() => format!("{}(…)  (standard library)", s.name),
        Kind::Call => format!("{}(…)  (capability call: {})", s.name, s.text),
        Kind::Branch if s.name == "match" => format!("because of the match on {value}"),
        Kind::Branch if s.name == "while" => format!("because the loop condition was {value}"),
        Kind::Branch => format!("because the {} condition was {value}", s.name),
        Kind::Out => format!("output #{}: {value}", n.output),
        Kind::Send => "sent on a channel".to_string(),
        Kind::Recv => "received from a channel".to_string(),
        Kind::Fn | Kind::Arg | Kind::Clear | Kind::Spawn | Kind::Start => s.kind.word().to_string(),
    };
    if n.thread != "0" {
        text.push_str(&format!("  [thread {}]", n.thread));
    }
    if n.repeat {
        text.push_str("  (shown above)");
    } else if n.cut {
        text.push_str("  …");
    } else if n.unfollowed {
        text.push_str("  (the argument is not followed: a closure call, the standard library or the run's entry)");
    } else if n.children.is_empty() && matches!(s.kind, Kind::Bind | Kind::Ret | Kind::Param) {
        text.push_str("  (from constants)");
    }
    text
}

/// The answer as text: a header, then the tree, one node a line with its
/// place and source line.
pub fn text(root: &Node, sources: &Sources, header: &str) -> String {
    let mut rows: Vec<(String, String, String)> = Vec::new();
    fn walk(
        n: &Node,
        prefix: &str,
        last: bool,
        top: bool,
        sources: &Sources,
        rows: &mut Vec<(String, String, String)>,
    ) {
        let branch = if top {
            ""
        } else if last {
            "└─ "
        } else {
            "├─ "
        };
        let at = format!("{}:{}", sources.name(n.site.file), n.site.line);
        rows.push((
            format!("{prefix}{branch}{}", label(n)),
            at,
            sources.line(n.site.file, n.site.line),
        ));
        let inner = if top {
            String::new()
        } else if last {
            format!("{prefix}   ")
        } else {
            format!("{prefix}│  ")
        };
        let count = n.children.len() + usize::from(n.more > 0);
        for (i, c) in n.children.iter().enumerate() {
            walk(c, &inner, i + 1 == count, false, sources, rows);
        }
        if n.more > 0 {
            rows.push((
                format!("{inner}└─ … and {} more", n.more),
                String::new(),
                String::new(),
            ));
        }
    }
    walk(root, "", true, true, sources, &mut rows);
    let width = rows
        .iter()
        .map(|(l, _, _)| l.chars().count())
        .max()
        .unwrap_or(0)
        .min(72);
    let at_width = rows.iter().map(|(_, a, _)| a.len()).max().unwrap_or(0);
    let mut out = format!("{header}\n\n");
    for (l, at, src) in rows {
        let pad = width.saturating_sub(l.chars().count());
        let line = format!("{l}{}  {at:<at_width$}  {src}", " ".repeat(pad));
        out.push_str(line.trim_end());
        out.push('\n');
    }
    out
}

/// The answer as JSON.
pub fn json(root: &Node, sources: &Sources, fields: &str) -> String {
    use crate::json::quote;
    fn node(n: &Node, sources: &Sources) -> String {
        let s = &n.site;
        let kind = match s.kind {
            Kind::Bind => "binding",
            Kind::Param => "parameter",
            Kind::Ret => "return",
            Kind::Call if s.text.is_empty() => "call",
            Kind::Call => "capability",
            Kind::Branch => "branch",
            Kind::Out => "output",
            Kind::Send => "send",
            Kind::Recv => "receive",
            Kind::Fn | Kind::Arg | Kind::Clear | Kind::Spawn | Kind::Start => s.kind.word(),
        };
        let mut out = format!(
            r#"{{"kind":{},"function":{},"file":{},"line":{},"col":{},"source":{}"#,
            quote(kind),
            quote(&s.func),
            quote(sources.name(s.file)),
            s.line,
            s.col,
            quote(&sources.line(s.file, s.line)),
        );
        if !s.name.is_empty() {
            let key = match s.kind {
                Kind::Call => "callee",
                Kind::Branch => "keyword",
                _ => "name",
            };
            out.push_str(&format!(",{}:{}", quote(key), quote(&s.name)));
        }
        if !s.text.is_empty() {
            out.push_str(&format!(r#","capabilities":{}"#, quote(&s.text)));
        }
        if let Some(v) = &n.value {
            out.push_str(&format!(r#","value":{}"#, quote(v)));
        }
        if n.output > 0 {
            out.push_str(&format!(r#","output":{}"#, n.output));
        }
        out.push_str(&format!(r#","thread":{}"#, quote(&n.thread)));
        for (flag, key) in [
            (n.control, "control"),
            (n.repeat, "shown_above"),
            (n.cut, "cut"),
            (n.unfollowed, "argument_not_followed"),
        ] {
            if flag {
                out.push_str(&format!(r#","{key}":true"#));
            }
        }
        if n.more > 0 {
            out.push_str(&format!(r#","more":{}"#, n.more));
        }
        let children: Vec<String> = n.children.iter().map(|c| node(c, sources)).collect();
        out.push_str(&format!(r#","children":[{}]}}"#, children.join(",")));
        out
    }
    format!("{{{fields},\"tree\":{}}}", node(root, sources))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sites_and_shapes_round_trip() {
        let sites = vec![
            Site {
                kind: Kind::Bind,
                func: "main".into(),
                file: 0,
                line: 3,
                col: 5,
                name: "total".into(),
                reads: vec![1, 4],
                shape: 2,
                a: 7,
                b: 0,
                text: String::new(),
            },
            Site {
                kind: Kind::Call,
                func: "main".into(),
                file: 1,
                line: 9,
                col: 2,
                name: "env_var".into(),
                reads: Vec::new(),
                shape: 0,
                a: 0,
                b: 0,
                text: "Env".into(),
            },
        ];
        let shapes = vec![
            Shape::None,
            Shape::Int,
            Shape::Str,
            Shape::Enum(
                "Option".into(),
                vec![("None".into(), vec![]), ("Some".into(), vec![(2, 8)])],
            ),
            Shape::Struct("P".into(), vec![("x".into(), 1), ("s".into(), 4)]),
            Shape::Secret,
            Shape::Opaque("Chan[Int]".into()),
            Shape::Array(1),
        ];
        let (s, t) = decode(&encode(&sites, &shapes)).unwrap();
        assert_eq!(s, sites);
        assert_eq!(t, shapes);
    }

    #[test]
    fn values_are_read_from_memory_and_secrets_are_hidden() {
        // A string "hi" at 16, `Some("hi")` at 32, a secret at 48.
        let mut mem = [0u8; 64];
        mem[16..20].copy_from_slice(&2u32.to_le_bytes());
        mem[20..22].copy_from_slice(b"hi");
        mem[32..36].copy_from_slice(&1u32.to_le_bytes());
        mem[40..48].copy_from_slice(&16u64.to_le_bytes());
        let read = |a: u32, n: u32| mem.get(a as usize..(a + n) as usize).map(<[u8]>::to_vec);
        let shapes = vec![
            Shape::None,
            Shape::Str,
            Shape::Enum(
                "Option".into(),
                vec![("None".into(), vec![]), ("Some".into(), vec![(1, 8)])],
            ),
            Shape::Secret,
        ];
        assert_eq!(render(&shapes, 1, 16, &read), "\"hi\"");
        assert_eq!(render(&shapes, 2, 32, &read), "Some(\"hi\")");
        assert_eq!(render(&shapes, 3, 16, &read), "***");
    }
}
