//! Ayu: a statically typed, functional language that compiles to WebAssembly.
//!
//! Pipeline: source -> [`lexer`] -> [`parser`] -> [`typeck`] -> [`codegen`] -> `.wasm`
//!
//! The modules that run programs (`runtime`, `sched`, `replay`, `trace`) need the
//! `run` feature, and compiling Wasm to machine code (`ayu run`, `ayu test`) the
//! `runner` feature, which is on by default and includes `run`. With `run` alone
//! the crate runs code compiled ahead of time: that is `ayu-runner`. Without
//! either it only compiles programs, and builds for wasm32: the site's playground
//! is the compiler in a page.

pub mod a11y;
#[cfg(feature = "run")]
pub mod admin;
pub mod ast;
pub mod budget;
pub mod caps;
pub mod checked;
pub mod cli;
pub mod coalesce;
pub mod codegen;
pub mod compat;
pub mod cost;
#[cfg(feature = "runner")]
pub mod counterfactual;
pub mod counts;
#[cfg(feature = "run")]
pub mod db;
#[cfg(feature = "runner")]
pub mod dbcheck;
pub mod dead_arms;
pub mod derive;
pub mod derived;
#[cfg(feature = "run")]
pub mod dev;
pub mod diff;
#[cfg(feature = "runner")]
pub mod diff_inputs;
pub mod dirs;
pub mod docs;
pub mod dts;
pub mod effects;
pub mod endpoints;
pub mod entry;
pub mod error;
pub mod exe;
pub mod experimental;
pub mod fill;
pub mod fmt;
mod fmt_commas;
mod fmt_contracts;
pub mod given;
pub mod head;
pub mod holes;
pub mod hot_lines;
pub mod js;
pub mod json;
mod json_root;
pub mod lang_version;
pub mod layout;
pub mod lexer;
pub mod line_costs;
pub mod linear;
pub mod lines;
pub mod lint;
pub mod log;
#[cfg(feature = "runner")]
pub mod lsp;
pub mod mcp;
pub mod module;
pub mod mutate;
mod nested_writes;
pub mod owners;
pub mod package;
pub mod parser;
mod parts;
pub mod peers;
pub mod perceus;
pub mod pii_mark;
pub mod procs;
pub mod prune;
pub mod range;
#[cfg(feature = "run")]
pub mod record_key;
pub mod region;
#[cfg(feature = "run")]
pub mod replay;
mod rows;
#[cfg(feature = "run")]
pub mod runtime;
#[cfg(feature = "run")]
pub mod sched;
pub mod screens;
pub mod sealed;
pub mod selfhost;
pub mod semconv;
pub mod small_structs;
pub mod sources;
pub mod std_proofs;
pub mod styles;
pub mod tags;
#[cfg(feature = "runner")]
pub mod testcache;
#[cfg(feature = "runner")]
pub mod testplan;
mod threads;
#[cfg(feature = "run")]
pub mod tls;
#[cfg(feature = "run")]
pub mod trace;
pub mod typeck;
pub mod types;
pub mod tzdata;
pub mod updates;
pub mod verify;
pub mod web;
pub mod why;

pub use error::CompileError;

/// Whether `test` blocks are part of the program.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Mode {
    /// A normal build: tests are left out entirely.
    Build,
    /// `ayu test` and `ayu check`: tests are checked, and exported as `test:<name>`.
    /// `bench` blocks are checked too, and left out of the module.
    Test,
    /// `ayu bench`: the `bench` blocks are exported as `bench:<name>`, and
    /// the tests left out.
    Bench,
}

/// The stack the compiler runs on. Its stages walk the program's tree by
/// recursion, as deep as the parser lets it nest (`parser::MAX_NESTING` and
/// `MAX_HEIGHT`); a debug build's frames are many times a release build's,
/// and the 2 MB of a spawned thread (a test's, say) or the main thread's
/// 8 MB hold too few of them. Only what is used is ever mapped in.
pub const COMPILER_STACK: usize = 256 << 20;

thread_local! {
    /// Whether this thread has [`COMPILER_STACK`]: started by [`on_compiler_stack`].
    static ON_COMPILER_STACK: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

/// Runs `f` on a thread with [`COMPILER_STACK`], unless this is one already,
/// and waits for it. Each entry point of the compiler goes through it, so
/// that an embedder's thread, whatever its stack, compiles what the `ayu`
/// command compiles. A panic in `f` is resumed here. Starting the thread
/// takes tens of microseconds; on the web, which has no threads, `f` runs
/// where it is called, on the stack the host gives it.
pub fn on_compiler_stack<T: Send>(f: impl FnOnce() -> T + Send) -> T {
    if cfg!(target_family = "wasm") || ON_COMPILER_STACK.get() {
        return f();
    }
    let name = std::thread::current().name().unwrap_or("ayu").to_string();
    // The capabilities the program declares are kept per thread
    // (`effects::declare`): they go to the compiler's thread and back.
    let declared = effects::declared();
    std::thread::scope(|scope| {
        let thread = std::thread::Builder::new()
            .name(name)
            .stack_size(COMPILER_STACK)
            .spawn_scoped(scope, || {
                ON_COMPILER_STACK.set(true);
                effects::set_declared(declared);
                let out = f();
                (out, effects::declared())
            })
            .expect("starting the compiler's thread");
        match thread.join() {
            Ok((out, declared)) => {
                effects::set_declared(declared);
                out
            }
            // The panic was reported on its thread; go on with it here.
            Err(panic) => std::panic::resume_unwind(panic),
        }
    })
}

/// Parses and type-checks source code, without its tests.
pub fn check(src: &str) -> Result<typeck::TProgram, CompileError> {
    check_mode(src, Mode::Build)
}

/// Parses and type-checks source code. A program given as text can import
/// the standard packages, which are built into the compiler, and no others;
/// see [`check_path`].
pub fn check_mode(src: &str, mode: Mode) -> Result<typeck::TProgram, CompileError> {
    on_compiler_stack(|| check_text(src, mode))
}

fn check_text(src: &str, mode: Mode) -> Result<typeck::TProgram, CompileError> {
    let tokens = lexer::lex(src)?;
    let mut program = parser::parse(tokens, src)?;
    if program.imports.is_empty() {
        experimental::in_a_file(&program.experimental)?;
        derived::resolve(&mut program.items)?;
        return check_program(program, mode, &[], Default::default());
    }
    let mut files = Vec::new();
    let program = package::load_text_into(src, &mut files)?;
    check_program(program, mode, &files, Default::default())
}

/// [`check_mode`], with the functions named in `prelude` taken as the
/// prelude's, so that they may call what only the prelude may, such as
/// `hash_seed()`. For the tests that check what the host sets in a module
/// (`tests/hash_seed.rs`); no command compiles a program this way.
#[doc(hidden)]
pub fn check_with_prelude_fns(
    src: &str,
    mode: Mode,
    prelude: &[&str],
) -> Result<typeck::TProgram, CompileError> {
    on_compiler_stack(|| {
        let tokens = lexer::lex(src)?;
        let mut program = parser::parse(tokens, src)?;
        for item in &mut program.items {
            if let ast::Item::Fn(f) = item
                && prelude.contains(&f.name.as_str())
            {
                // The prelude's, and so for the program to call.
                f.prelude = true;
                f.public = true;
            }
        }
        derived::resolve(&mut program.items)?;
        check_program(program, mode, &[], Default::default())
    })
}

/// Loads the program at `path` (a file, or a directory: the main package)
/// with the packages it imports, and type-checks it. `files` receives the
/// source files, indexed by [`error::Span::file`]; see [`package::describe`].
pub fn check_path(
    path: &std::path::Path,
    mode: Mode,
    files: &mut Vec<std::path::PathBuf>,
) -> Result<typeck::TProgram, CompileError> {
    on_compiler_stack(|| {
        let (program, versions) = phase("load and parse", || package::load_versioned(path, files))?;
        check_program(program, mode, files, versions)
    })
}

/// [`check_path`] without the Perceus pass, which plans memory for the code
/// that is generated and refuses nothing: for a caller that only reports
/// what the checks found, as `ayu check` does. The program it gives is not
/// one to generate code from.
pub fn check_path_unplanned(
    path: &std::path::Path,
    mode: Mode,
    files: &mut Vec<std::path::PathBuf>,
) -> Result<typeck::TProgram, CompileError> {
    on_compiler_stack(|| {
        let (mut program, versions) =
            phase("load and parse", || package::load_versioned(path, files))?;
        // What a check of one body reads from the others, which the records
        // do not know: JavaScript's types are followed from call to call,
        // and so is what a page shows.
        let across = files.iter().any(|f| {
            let f = f.to_string_lossy();
            f.contains("/html/") || f.contains("/browser/") || !f.ends_with(".ayu")
        }) || program.items.iter().any(|item| match item {
            ast::Item::Struct(s) => s.attrs.iter().any(|a| a.name == parser::LINEAR_ATTR),
            ast::Item::Enum(e) => e.attrs.iter().any(|a| a.name == parser::LINEAR_ATTR),
            _ => false,
        });
        let texts = program.texts.take().filter(|_| !across);
        let records = texts.as_ref().and_then(|texts| {
            // (A map's entries come in no order of their own.)
            let mut packages: Vec<_> = versions.packages.iter().collect();
            packages.sort_by(|a, b| a.0.cmp(b.0));
            let more = format!("{mode:?} {:?} {packages:?}", versions.main);
            checked::Records::open(path, texts, &more)
        });
        let mut passed = match (&records, &texts) {
            (Some(records), Some(texts)) => records.passed(texts),
            _ => Default::default(),
        };
        let typed =
            match check_program_passed(program, mode, files, versions, |_| {}, false, &passed) {
                // The limit on generic instances is the whole program's, and
                // the bodies left out are counted as at most what they made:
                // past it, a check of everything says whether it is reached.
                Err(e) if e.message == typeck::TOO_MANY && !passed.fns.is_empty() => {
                    passed = Default::default();
                    files.clear();
                    let (program, versions) = package::load_versioned(path, files)?;
                    check_program_passed(program, mode, files, versions, |_| {}, false, &passed)?
                }
                typed => typed?,
            };
        if let (Some(records), Some(texts)) = (&records, &texts)
            && typed.holes.is_empty()
        {
            records.keep(texts, passed.made + passed.now.get());
        }
        Ok(typed)
    })
}

/// [`check_path`], letting `edit` change the program as it was read, before
/// it is checked: `ayu screens` adds a function to it.
pub fn check_path_edited(
    path: &std::path::Path,
    mode: Mode,
    files: &mut Vec<std::path::PathBuf>,
    edit: impl FnOnce(&mut ast::Program) -> Result<(), CompileError> + Send,
) -> Result<typeck::TProgram, CompileError> {
    on_compiler_stack(|| {
        let (mut program, versions) =
            phase("load and parse", || package::load_versioned(path, files))?;
        edit(&mut program)?;
        check_program(program, mode, files, versions)
    })
}

/// Type-checks the standard package `path` (`std/yaml`) as a program that
/// imports it compiles it: qualified, from the files built into the compiler.
/// `files` as in [`check_path`]; the package's own are named
/// `<std>/yaml/yaml.ayu`.
pub fn check_std(
    path: &str,
    mode: Mode,
    files: &mut Vec<std::path::PathBuf>,
) -> Result<typeck::TProgram, CompileError> {
    on_compiler_stack(|| {
        let program = package::load_text_into(&format!("import {path:?}\n"), files)?;
        check_program(program, mode, files, Default::default())
    })
}

/// [`check_std`], with the standard packages read from `std_root`, a
/// directory laid out as `src/std` (`json/json.ayu`): an older version of
/// them, for `ayu diff`.
pub fn check_std_from(
    path: &str,
    std_root: &std::path::Path,
    mode: Mode,
    files: &mut Vec<std::path::PathBuf>,
) -> Result<typeck::TProgram, CompileError> {
    on_compiler_stack(|| {
        let program =
            package::load_text_with(&format!("import {path:?}\n"), files, Some(std_root))?;
        check_program(program, mode, files, Default::default())
    })
}

/// [`check_path`], letting `before` change the typed program before the
/// Perceus pass (which plans memory for exactly the code that remains):
/// `ayu build --verify` drops proved checks there.
pub fn check_path_with(
    path: &std::path::Path,
    mode: Mode,
    files: &mut Vec<std::path::PathBuf>,
    before: impl FnOnce(&mut typeck::TProgram) + Send,
) -> Result<typeck::TProgram, CompileError> {
    on_compiler_stack(|| {
        ahead(|| {
            std::sync::LazyLock::force(&PARSED_PRELUDE);
        });
        let (program, versions) = phase("load and parse", || package::load_versioned(path, files))?;
        std_proofs::read_ahead(&program);
        check_program_with(program, mode, files, versions, before)
    })
}

/// Runs one phase of the compiler; with `AYU_TIMINGS` set, prints how long
/// it took to stderr.
pub fn phase<T>(name: &str, f: impl FnOnce() -> T) -> T {
    static ON: std::sync::LazyLock<bool> =
        std::sync::LazyLock::new(|| std::env::var_os("AYU_TIMINGS").is_some());
    if !*ON {
        return f();
    }
    let start = std::time::Instant::now();
    let out = f();
    eprintln!(
        "timing: {name:<16} {:>8.1}ms",
        start.elapsed().as_secs_f64() * 1000.0
    );
    out
}

/// Type-checks a loaded program. `files` are its source files, indexed by
/// [`error::Span::file`] (empty for a program given as text).
fn check_program(
    program: ast::Program,
    mode: Mode,
    files: &[std::path::PathBuf],
    versions: lang_version::Versions,
) -> Result<typeck::TProgram, CompileError> {
    check_program_with(program, mode, files, versions, |_| {})
}

fn check_program_with(
    program: ast::Program,
    mode: Mode,
    files: &[std::path::PathBuf],
    versions: lang_version::Versions,
    before: impl FnOnce(&mut typeck::TProgram),
) -> Result<typeck::TProgram, CompileError> {
    check_program_planned(program, mode, files, versions, before, true)
}

/// [`check_program_with`]; `planned` is whether the Perceus pass runs.
fn check_program_planned(
    program: ast::Program,
    mode: Mode,
    files: &[std::path::PathBuf],
    versions: lang_version::Versions,
    before: impl FnOnce(&mut typeck::TProgram),
    planned: bool,
) -> Result<typeck::TProgram, CompileError> {
    check_program_passed(
        program,
        mode,
        files,
        versions,
        before,
        planned,
        &Default::default(),
    )
}

/// [`check_program_planned`], without the bodies of the functions in
/// `passed` ([`typeck::check_but`]).
fn check_program_passed(
    mut program: ast::Program,
    mode: Mode,
    files: &[std::path::PathBuf],
    versions: lang_version::Versions,
    before: impl FnOnce(&mut typeck::TProgram),
    planned: bool,
    passed: &typeck::Passed,
) -> Result<typeck::TProgram, CompileError> {
    prepare(&mut program)?;
    program.items.retain(|item| match item {
        ast::Item::Fn(f) if f.test.is_some() => match mode {
            Mode::Build => false,
            Mode::Test => true,
            Mode::Bench => f.is_bench(),
        },
        _ => true,
    });
    no_test_in_production(&program)?;
    if mode == Mode::Test {
        add_same_as_tests(&mut program);
        add_cost_tests(&mut program);
    }
    lower_cases(&mut program)?;
    lower_for_tests(&mut program);
    // The file names an error's provenance shows (SPEC §5): `config.ayu:12`.
    let names: Vec<String> = files
        .iter()
        .map(|f| {
            f.file_name().map_or_else(
                || f.display().to_string(),
                |n| n.to_string_lossy().into_owned(),
            )
        })
        .collect();
    let mut typed = phase("type check", || {
        typeck::check_but(&program, &names, versions.clone(), passed)
    })?;
    if pii_mark::mark(&mut program.items, &pii_mark::elements(&typed)) {
        typed = phase("type check", || {
            typeck::check_but(&program, &names, versions, passed)
        })?;
    }
    // `same as` runs both functions only in a test (SPEC §7, `same as`).
    if mode == Mode::Test {
        for f in &mut typed.funcs {
            let same = std::mem::take(&mut f.same);
            f.ensures.extend(same);
        }
    }
    if mode != Mode::Bench {
        // Checked, and then nothing's root: codegen leaves it out.
        for f in typed.funcs.iter_mut().filter(|f| f.bench) {
            f.test = None;
        }
    }
    typed.js_uses = phase("JavaScript's types", || dts::check(&program, &typed, files))?;
    phase("linear types", || linear::check(&program, &typed))?;
    phase("time zones", || tzdata::check(&typed))?;
    before(&mut typed);
    if planned {
        json_root::lower(&mut typed);
        typed.regions = true;
        phase("perceus", || perceus::optimize(&mut typed));
    }
    Ok(typed)
}

/// The types a program gives `Arbitrary`, by name.
pub(crate) fn arbitrary_types(program: &ast::Program) -> std::collections::HashSet<String> {
    program
        .items
        .iter()
        .filter_map(|item| match item {
            ast::Item::Impl(i) if i.trait_ref.as_ref().is_some_and(|t| t.name == "Arbitrary") => {
                match &i.self_ty {
                    ast::TypeExpr::Named(n, args, _) if args.is_empty() => Some(n.clone()),
                    _ => None,
                }
            }
            _ => None,
        })
        .collect()
}

/// Whether a test can make a value of a type: the prelude gives it
/// `Arbitrary`, or the program does (`own`).
pub(crate) fn generated_type(t: &ast::TypeExpr, own: &std::collections::HashSet<String>) -> bool {
    let ast::TypeExpr::Named(n, args, _) = t else {
        return false;
    };
    let all = || args.iter().all(|a| generated_type(a, own));
    match (n.as_str(), args.len()) {
        ("Int" | "Float" | "Float32" | "Bool" | "Char" | "String" | "Bytes", 0) => true,
        ("Array" | "List" | "Option", 1) | ("Result" | "Tuple2", 2) | ("Tuple3", 3) => all(),
        (_, 0) => own.contains(n),
        _ => false,
    }
}

/// A `for` test for each `same as f` of the main package (SPEC §7.1) whose
/// function's parameters all have `Arbitrary`: `ayu test` calls the
/// function with inputs its `requires` allows, which compares it with `f`
/// (see `check_program_with`), without a test written for it.
fn add_same_as_tests(program: &mut ast::Program) {
    use ast::{Expr, ExprKind, Stmt};
    let own = arbitrary_types(program);
    let mut tests = Vec::new();
    for item in &program.items {
        let ast::Item::Fn(f) = item else { continue };
        let Some(same) = f
            .contracts
            .iter()
            .find(|c| c.kind == ast::ContractKind::Same)
        else {
            continue;
        };
        let simple = (f.package.is_empty()
            || f.attrs
                .iter()
                .any(|a| a.name == parser::SAME_AS_TESTED_ATTR))
            && !f.prelude
            && f.owner.is_none()
            && f.generics.is_empty()
            && f.effects.is_empty()
            && f.params.iter().all(|p| {
                p.name.starts_with(|c: char| c.is_ascii_lowercase()) && generated_type(&p.ty, &own)
            });
        if !simple {
            continue;
        }
        let span = same.span;
        let at = |kind| Expr { kind, span };
        let call = at(ExprKind::Call(
            f.name.clone(),
            f.params
                .iter()
                .map(|p| at(ExprKind::Var(p.name.clone())))
                .collect(),
        ));
        let call = Stmt::Let {
            name: "_".into(),
            mutable: false,
            ty: None,
            value: call,
            span,
        };
        let allowed = f
            .contracts
            .iter()
            .filter(|c| c.kind == ast::ContractKind::Requires)
            .map(|c| c.expr.clone())
            .reduce(|a, b| at(ExprKind::Binary(ast::BinOp::And, Box::new(a), Box::new(b))));
        let stmts = match allowed {
            None => vec![call],
            Some(cond) => vec![Stmt::Expr(at(ExprKind::If(
                Box::new(cond),
                ast::Block {
                    stmts: vec![call],
                    tail: None,
                    span,
                },
                None,
            )))],
        };
        let name = format!("same as {}: {}", same.text, f.name);
        tests.push(ast::Item::Fn(ast::FnDecl {
            prelude: false,
            attrs: Vec::new(),
            package: String::new(),
            name: format!("test {name:?}"),
            generics: Vec::new(),
            bounds: Vec::new(),
            owner: None,
            effect_params: Vec::new(),
            public: false,
            params: f
                .params
                .iter()
                .map(|p| ast::Param { span, ..p.clone() })
                .collect(),
            ret: None,
            effects: Vec::new(),
            contracts: Vec::new(),
            test: Some(name),
            cases: Vec::new(),
            case_of: None,
            body: at(ExprKind::Block(ast::Block {
                stmts,
                tail: None,
                span,
            })),
            span,
        }));
    }
    program.items.extend(tests);
}

/// A test for each `cost` of the main package (SPEC §7.1, `cost`): it calls
/// the function with inputs of three sizes and `assert_scales` decides
/// whether its work grows as the clause says:
///
/// ```text
/// test "cost n * log(n) where n = xs.len(): sort" {
///   gen_once()
///   let other: T = gen_input("other")
///   assert_scales(GrowsNLogN, from: 64, make: fn(size: Int) -> Array[Int] { gen_sized_array(size) },
///     run: fn(xs: Array[Int]) { sort(xs, other) })
/// }
/// ```
///
/// A type parameter is `Int` there. The other parameters are made once,
/// from their types; a function with one whose type has no `Arbitrary` is
/// not measured.
fn add_cost_tests(program: &mut ast::Program) {
    use ast::{Expr, ExprKind, Stmt, TypeExpr};
    fn ints(t: &TypeExpr, generics: &[String]) -> TypeExpr {
        match t {
            TypeExpr::Named(n, args, span) if args.is_empty() && generics.contains(n) => {
                TypeExpr::Named("Int".into(), Vec::new(), *span)
            }
            TypeExpr::Named(n, args, span) => TypeExpr::Named(
                n.clone(),
                args.iter().map(|a| ints(a, generics)).collect(),
                *span,
            ),
            other => other.clone(),
        }
    }
    let own = arbitrary_types(program);
    let mut tests = Vec::new();
    for item in &program.items {
        let ast::Item::Fn(f) = item else { continue };
        let Some(c) = f
            .contracts
            .iter()
            .find(|c| c.kind == ast::ContractKind::Cost)
        else {
            continue;
        };
        let Ok(cost) = cost::read(f, c) else { continue };
        let types: Vec<TypeExpr> = f.params.iter().map(|p| ints(&p.ty, &f.generics)).collect();
        let simple = f.package.is_empty()
            && !f.prelude
            && f.owner.is_none()
            && types.iter().all(|t| generated_type(t, &own));
        if !simple {
            continue;
        }
        let span = c.span;
        let at = |kind| Expr { kind, span };
        let call = |name: &str, args: Vec<Expr>| at(ExprKind::Call(name.into(), args));
        // The prelude's, whatever the program has of that name.
        let prelude = |name: &str, args| call(&format!("{PRELUDE_PREFIX}{name}"), args);
        let text = |t: &str| at(ExprKind::Str(t.into()));
        let mut stmts = vec![Stmt::Expr(prelude("gen_run_once", Vec::new()))];
        for (i, p) in f.params.iter().enumerate() {
            if i != cost.param {
                stmts.push(Stmt::Let {
                    name: p.name.clone(),
                    mutable: false,
                    ty: Some(types[i].clone()),
                    value: prelude("gen_input", vec![text(&p.name)]),
                    span,
                });
            }
        }
        let sized = &types[cost.param];
        let size = at(ExprKind::Var("size".into()));
        let made = match sized {
            TypeExpr::Named(n, _, _) if n == "Array" => prelude("gen_sized_array", vec![size]),
            TypeExpr::Named(n, _, _) if n == "List" => prelude("gen_sized_list", vec![size]),
            TypeExpr::Named(n, _, _) if n == "String" => prelude("gen_sized_string", vec![size]),
            _ => size,
        };
        let lambda = |param: (&str, TypeExpr), ret: Option<TypeExpr>, body: Expr| {
            at(ExprKind::Lambda {
                params: vec![(param.0.into(), Some(param.1), span)],
                ret,
                effects: Vec::new(),
                body: Box::new(body),
            })
        };
        let make = lambda(
            ("size", TypeExpr::Named("Int".into(), Vec::new(), span)),
            Some(sized.clone()),
            made,
        );
        let args = f
            .params
            .iter()
            .map(|p| at(ExprKind::Var(p.name.clone())))
            .collect();
        let run = lambda(
            (&f.params[cost.param].name, sized.clone()),
            None,
            call(&f.name, args),
        );
        let from = at(ExprKind::Int(64));
        stmts.push(Stmt::Expr(at(ExprKind::Call(
            format!("{PRELUDE_PREFIX}assert_scales"),
            vec![
                at(ExprKind::Ctor(cost.growth.into(), Vec::new())),
                at(ExprKind::Labelled("from".into(), Box::new(from))),
                at(ExprKind::Labelled("make".into(), Box::new(make))),
                at(ExprKind::Labelled("run".into(), Box::new(run))),
            ],
        ))));
        let name = format!("cost {}: {}", c.text, f.name);
        tests.push(ast::Item::Fn(ast::FnDecl {
            prelude: false,
            attrs: Vec::new(),
            package: String::new(),
            name: format!("test {name:?}"),
            generics: Vec::new(),
            bounds: Vec::new(),
            owner: None,
            effect_params: Vec::new(),
            public: false,
            params: Vec::new(),
            ret: None,
            effects: Vec::new(),
            contracts: Vec::new(),
            test: Some(name),
            cases: Vec::new(),
            case_of: None,
            body: at(ExprKind::Block(ast::Block {
                stmts,
                tail: None,
                span,
            })),
            span,
        }));
    }
    program.items.extend(tests);
}

/// `Test` is a test's and its helpers' (SPEC §12.2): `main` and a function
/// the program exports do not take it, so nothing that runs in production
/// does.
fn no_test_in_production(program: &ast::Program) -> Result<(), CompileError> {
    for item in &program.items {
        let ast::Item::Fn(f) = item else { continue };
        if f.test.is_some() || f.owner.is_some() || !f.package.is_empty() || f.prelude {
            continue;
        }
        if !(f.public || f.name == "main") {
            continue;
        }
        if let Some((_, span)) = f.effects.iter().find(|(e, _)| e == "Test") {
            return Err(CompileError::new(
                *span,
                format!(
                    "'{}' runs in production, so it does not take `Test`: only a test and the functions it calls do",
                    f.name
                ),
            ));
        }
    }
    Ok(())
}

/// The name of the function a test's case is (see [`lower_cases`]), as a
/// failure in it names it.
pub fn case_body_name(test: &str, case: &str) -> String {
    format!("case {case:?} of test {test:?}")
}

/// Makes each test with cases (SPEC §12.2) a test for each case, named
/// `test / case`, whose body is the test's `each case` block, and the case
/// a function of its own (`case_body_name`), with its `for` inputs made as
/// a test's are. `run case(v)` becomes a `CaseRun`: the host runs the case
/// with `v`, which the case's parameter reads (`CaseValue`) and `each case`
/// keeps. A case that takes no value gets none, and `v` is still worked out.
pub fn lower_cases(program: &mut ast::Program) -> Result<(), CompileError> {
    use ast::{Expr, ExprKind, Stmt};
    let mut out = Vec::new();
    let mut tests = 0;
    for item in std::mem::take(&mut program.items) {
        let ast::Item::Fn(f) = item else {
            out.push(item);
            continue;
        };
        if f.cases.is_empty() {
            out.push(ast::Item::Fn(f));
            continue;
        }
        let test = f.test.clone().unwrap_or_default();
        let ExprKind::Block(each) = &f.body.kind else {
            unreachable!("a test's `each case` is a block")
        };
        check_run_case_places(each)?;
        for (j, case) in f.cases.iter().enumerate() {
            let of = ast::CaseOf {
                test: tests,
                case: j as u32,
                test_name: test.clone(),
                case_name: case.name.clone(),
                takes_value: case.param.is_some(),
                has_for: !case.inputs.is_empty(),
                body: true,
            };
            // The case: its value, its inputs, then what it says.
            let made = |p: &ast::Param, kind| Stmt::Let {
                value: Expr { kind, span: p.span },
                name: p.name.clone(),
                mutable: false,
                ty: Some(p.ty.clone()),
                span: p.span,
            };
            let mut stmts: Vec<Stmt> = case
                .param
                .iter()
                .map(|p| made(p, ExprKind::CaseValue(Box::new(p.ty.clone()))))
                .collect();
            stmts.extend(case.inputs.iter().map(|p| {
                made(
                    p,
                    ExprKind::Call(
                        format!("{PRELUDE_PREFIX}gen_input"),
                        vec![Expr {
                            kind: ExprKind::Str(p.name.clone()),
                            span: p.span,
                        }],
                    ),
                )
            }));
            stmts.extend(case.body.stmts.iter().cloned());
            let body = ast::Block {
                stmts,
                tail: case.body.tail.clone(),
                span: case.body.span,
            };
            out.push(ast::Item::Fn(ast::FnDecl {
                name: case_body_name(&test, &case.name),
                params: Vec::new(),
                ret: None,
                test: None,
                cases: Vec::new(),
                case_of: Some(Box::new(of.clone())),
                public: false,
                body: Expr {
                    span: body.span,
                    kind: ExprKind::Block(body),
                },
                span: case.span,
                ..f.clone()
            }));
            // The test of the case: `each case`, running it.
            let mut each = each.clone();
            let mut bad = None;
            let mut run = |e: &mut Expr| {
                let ExprKind::RunCase(value) = &mut e.kind else {
                    return;
                };
                let value = value.take();
                if value.is_none()
                    && let Some(p) = &case.param
                {
                    bad.get_or_insert(CompileError::new(
                        e.span,
                        format!(
                            "case {:?} takes a value ({}), and `run case()` gives none",
                            case.name, p.name
                        ),
                    ));
                }
                e.kind = ExprKind::CaseRun {
                    test: tests,
                    case: j as u32,
                    value,
                    param: case.param.as_ref().map(|p| Box::new(p.ty.clone())),
                };
            };
            for st in &mut each.stmts {
                match st {
                    Stmt::Let { value, .. } => value.walk_mut(&mut run),
                    Stmt::Expr(e) => e.walk_mut(&mut run),
                }
            }
            if let Some(t) = &mut each.tail {
                t.walk_mut(&mut run);
            }
            if let Some(e) = bad {
                return Err(e);
            }
            let name = format!("{test} / {}", case.name);
            out.push(ast::Item::Fn(ast::FnDecl {
                name: format!("test {name:?}"),
                test: Some(name),
                cases: Vec::new(),
                case_of: Some(Box::new(ast::CaseOf { body: false, ..of })),
                params: Vec::new(),
                body: Expr {
                    span: each.span,
                    kind: ExprKind::Block(each),
                },
                ..f.clone()
            }));
        }
        tests += 1;
    }
    program.items = out;
    Ok(())
}

/// `run case` runs one case, once: it is not in a loop or a function value.
fn check_run_case_places(each: &ast::Block) -> Result<(), CompileError> {
    use ast::{ExprKind, Stmt};
    let mut each = each.clone();
    let mut bad: Option<CompileError> = None;
    let mut look = |e: &mut ast::Expr| {
        let inner = match &mut e.kind {
            ExprKind::While(..)
            | ExprKind::For(..)
            | ExprKind::Lambda { .. }
            | ExprKind::Spawn(..) => e,
            _ => return,
        };
        let mut found = None;
        inner.walk_mut(&mut |x: &mut ast::Expr| {
            if matches!(x.kind, ExprKind::RunCase(_)) {
                found.get_or_insert(x.span);
            }
        });
        if let Some(at) = found {
            bad.get_or_insert(CompileError::new(
                at,
                "`run case` runs the case once, so it is not in a loop or a function value",
            ));
        }
    };
    for st in &mut each.stmts {
        match st {
            Stmt::Let { value, .. } => value.walk_mut(&mut look),
            Stmt::Expr(e) => e.walk_mut(&mut look),
        }
    }
    if let Some(t) = &mut each.tail {
        t.walk_mut(&mut look);
    }
    bad.map_or(Ok(()), Err)
}

/// Makes each `for` test's inputs (SPEC §12.2) the first lines of its body:
/// `test "t" for xs: Array[Int] { ... }` is run as `test "t" { let xs:
/// Array[Int] = gen_input("xs"); ... }`, which the prelude's `Arbitrary`
/// makes of the choices `ayu test` gives (see `runtime::testing`).
pub fn lower_for_tests(program: &mut ast::Program) {
    use ast::{Expr, ExprKind, Stmt};
    for item in &mut program.items {
        let ast::Item::Fn(f) = item else { continue };
        if f.test.is_none() || f.params.is_empty() {
            continue;
        }
        let mut stmts: Vec<Stmt> = std::mem::take(&mut f.params)
            .into_iter()
            .map(|p| Stmt::Let {
                value: Expr {
                    kind: ExprKind::Call(
                        format!("{PRELUDE_PREFIX}gen_input"),
                        vec![Expr {
                            kind: ExprKind::Str(p.name.clone()),
                            span: p.span,
                        }],
                    ),
                    span: p.span,
                },
                name: p.name,
                mutable: false,
                ty: Some(p.ty),
                span: p.span,
            })
            .collect();
        let span = f.body.span;
        let body = std::mem::replace(
            &mut f.body,
            Expr {
                kind: ExprKind::Unit,
                span,
            },
        );
        let tail = match body.kind {
            ExprKind::Block(b) => {
                stmts.extend(b.stmts);
                b.tail
            }
            _ => Some(Box::new(body)),
        };
        f.body = Expr {
            kind: ExprKind::Block(ast::Block { stmts, tail, span }),
            span,
        };
    }
}

/// The program as the type checker sees it: with the prelude's items, and
/// its tests, and its benches, checked for duplicate names. Public for `tests/selfhost.rs`,
/// which holds `selfhost/typeck` to it.
#[doc(hidden)]
pub fn prepare(program: &mut ast::Program) -> Result<(), CompileError> {
    add_prelude(program);
    let mut seen = std::collections::HashMap::new();
    for item in &program.items {
        if let ast::Item::Fn(f) = item
            && let Some(name) = &f.test
            && let Some(first) = seen.insert(f.name.clone(), f.span)
        {
            let kind = if f.is_bench() { "bench" } else { "test" };
            return Err(CompileError::new(
                f.span,
                format!(
                    "there is already a {kind} named {name:?} (line {})",
                    first.line
                ),
            ));
        }
    }
    Ok(())
}

/// The prelude, written in Ayu (`List` and the methods of built-in types):
/// `src/prelude/*.ayu` in the order of their names, a blank line between two (`build.rs`).
pub const PRELUDE: &str = include_str!(concat!(env!("OUT_DIR"), "/prelude.ayu"));

/// The file of `src/prelude` that line `line` of [`PRELUDE`] is from, and
/// its line there.
pub fn prelude_place(line: usize) -> Option<(&'static str, usize)> {
    include_str!(concat!(env!("OUT_DIR"), "/prelude.starts"))
        .lines()
        .filter_map(|l| {
            let (start, name) = l.split_once('\t')?;
            Some((start.parse::<usize>().ok()?, name))
        })
        .take_while(|(start, _)| *start <= line)
        .last()
        .map(|(start, name)| (name, line - start + 1))
}

/// The names an item defines: its own, and its constructors.
fn item_names(item: &ast::Item) -> Vec<&str> {
    match item {
        ast::Item::Fn(f) => vec![f.name.as_str()],
        ast::Item::Struct(s) => vec![s.name.as_str()],
        ast::Item::Enum(e) => std::iter::once(e.name.as_str())
            .chain(e.variants.iter().map(|v| v.name.as_str()))
            .collect(),
        ast::Item::Trait(t) => vec![t.name.as_str()],
        ast::Item::Capability(c) => vec![c.name.as_str()],
        ast::Item::Impl(_) => Vec::new(),
    }
}

/// The prelude, parsed once: [`add_prelude`] copies what a program gets of it.
static PARSED_PRELUDE: std::sync::LazyLock<ast::Program> = std::sync::LazyLock::new(|| {
    let tokens = lexer::lex(PRELUDE).expect("the prelude lexes");
    parser::parse(tokens, PRELUDE).expect("the prelude parses")
});

/// Runs `f`, whose result a static keeps, on a thread of its own: a build has
/// it by the time it needs it. On the web, which has no threads, it is worked
/// out where it is first needed.
fn ahead(f: impl FnOnce() + Send + 'static) {
    if !cfg!(target_family = "wasm") {
        // (Where no thread can be started, that is what happens as well.)
        let _ = std::thread::Builder::new()
            .stack_size(COMPILER_STACK)
            .spawn(f);
    }
}

/// Adds the prelude's items. Where the program defines a name the prelude
/// defines too (its own `List`, `Range` or `args`), the program's definition
/// is what the program's own name means:
///
/// - The prelude's type of that name (and its constructors) stays, as
///   `prelude:Range`, a name no program can write. The prelude's items refer
///   to it so, and imported packages find it before the program's (see
///   `typeck::find`): their `0..n` and `[a, b]` mean the prelude's types,
///   whatever the program calls its own.
/// - The prelude's function of that name stays in the same way, as
///   `prelude:float_to_string`. The prelude's bodies keep the plain name,
///   which `typeck` looks up there first: a program need not know the names
///   of the prelude's own functions to be free of them.
/// - The prelude's trait of that name is left out, and so is every prelude
///   item that refers to a name left out. (Not for a constructor of that
///   name, which is no trait.)
fn add_prelude(program: &mut ast::Program) {
    use std::collections::HashSet;
    let prelude = &*PARSED_PRELUDE;
    let ours: HashSet<&str> = program.items.iter().flat_map(item_names).collect();
    // A constructor is no trait, nor a method's owner: one called `Show`
    // hides neither the trait `Show` nor what refers to it.
    let hiding: HashSet<&str> = program
        .items
        .iter()
        .filter_map(|i| item_names(i).first().copied())
        .collect();
    // An impl block stays or goes as a whole: its header and its methods.
    let mut units: Vec<Vec<&ast::Item>> = Vec::new();
    for item in &prelude.items {
        let in_impl = matches!(item, ast::Item::Fn(f)
            if f.owner.as_ref().is_some_and(|o| matches!(units.last().and_then(|u| u.first()),
                Some(ast::Item::Impl(i)) if i.span == o.impl_span)));
        match units.last_mut() {
            Some(unit) if in_impl => unit.push(item),
            _ => units.push(vec![item]),
        }
    }
    let defines: Vec<HashSet<&str>> = units
        .iter()
        .map(|u| u.iter().flat_map(|i| item_names(i)).collect())
        .collect();
    let refers: Vec<HashSet<String>> = units
        .iter()
        .map(|u| {
            let mut names = HashSet::new();
            u.iter().for_each(|i| item_refs(i, &mut names));
            names
        })
        .collect();
    // A type is one unit: the struct or the enum.
    let is_type =
        |u: &Vec<&ast::Item>| matches!(u.as_slice(), [ast::Item::Struct(_)] | [ast::Item::Enum(_)]);
    let mut renamed: std::collections::HashMap<String, String> = std::collections::HashMap::new();
    for (u, unit) in units.iter().enumerate() {
        if is_type(unit) && defines[u].iter().any(|n| ours.contains(n)) {
            for n in &defines[u] {
                renamed.insert(n.to_string(), format!("{PRELUDE_PREFIX}{n}"));
            }
        }
    }
    // A function that is not a method.
    let is_fn =
        |u: &Vec<&ast::Item>| matches!(u.as_slice(), [ast::Item::Fn(f)] if f.owner.is_none());
    let mut out: Vec<bool> = defines
        .iter()
        .zip(&units)
        .map(|(d, u)| {
            // A method of a renamed type (`Range.len`) is renamed with it.
            let collides = |n: &&str| {
                hiding.contains(n)
                    && !n
                        .split_once('.')
                        .is_some_and(|(owner, _)| renamed.contains_key(owner))
            };
            !is_type(u) && !is_fn(u) && d.iter().any(collides)
        })
        .collect();
    loop {
        let gone: HashSet<&str> = (0..units.len())
            .filter(|&u| out[u])
            .flat_map(|u| defines[u].iter().copied())
            .filter(|n| !renamed.contains_key(*n))
            .collect();
        let mut changed = false;
        for u in 0..units.len() {
            if !out[u] && refers[u].iter().any(|n| gone.contains(n.as_str())) {
                out[u] = true;
                changed = true;
            }
        }
        if !changed {
            break;
        }
    }
    let taken: HashSet<String> = ours.iter().map(|n| n.to_string()).collect();
    for (u, unit) in units.iter().enumerate() {
        if out[u] {
            continue;
        }
        for item in unit {
            let mut item = (*item).clone();
            let prelude_attr = || ast::Attribute {
                name: parser::PRELUDE_ATTR.to_string(),
                args: Vec::new(),
                span: error::Span::default(),
            };
            match &mut item {
                ast::Item::Fn(f) => {
                    f.prelude = true;
                    if f.owner.is_none() && taken.contains(&f.name) {
                        f.name = format!("{PRELUDE_PREFIX}{}", f.name);
                    }
                }
                ast::Item::Struct(s) => s.attrs.push(prelude_attr()),
                ast::Item::Enum(e) => e.attrs.push(prelude_attr()),
                ast::Item::Trait(t) => t.prelude = true,
                _ => {}
            }
            if !renamed.is_empty() {
                rename_types(&mut item, &renamed);
            }
            program.items.push(item);
        }
    }
}

/// How the prelude's type or function `name` is called where the program has
/// one of its own by that name: `prelude:name`.
pub const PRELUDE_PREFIX: &str = "prelude:";

/// Renames the types and constructors `to` names, wherever `item` defines
/// or mentions them: `Range` -> `prelude:Range`, and a method `Range.len`
/// -> `prelude:Range.len`.
fn rename_types(item: &mut ast::Item, to: &std::collections::HashMap<String, String>) {
    use ast::{ExprKind, PatternKind, Stmt, TypeExpr};
    fn name(n: &mut String, to: &std::collections::HashMap<String, String>) {
        if let Some(new) = to.get(n.as_str()) {
            *n = new.clone();
        }
    }
    fn ty(t: &mut TypeExpr, to: &std::collections::HashMap<String, String>) {
        match t {
            TypeExpr::Named(n, args, _) => {
                name(n, to);
                args.iter_mut().for_each(|a| ty(a, to));
            }
            TypeExpr::Unit(_) => {}
            TypeExpr::Fn { params, ret, .. } => {
                params.iter_mut().for_each(|p| ty(p, to));
                if let Some(r) = ret {
                    ty(r, to);
                }
            }
        }
    }
    fn pattern(p: &mut ast::Pattern, to: &std::collections::HashMap<String, String>) {
        match &mut p.kind {
            PatternKind::Ctor(n, subs) => {
                name(n, to);
                subs.iter_mut().for_each(|s| pattern(s, to));
            }
            PatternKind::Struct(n, fields) => {
                name(n, to);
                fields.iter_mut().for_each(|(_, s, _)| pattern(s, to));
            }
            PatternKind::Seq(seq) => {
                seq.front.iter_mut().for_each(|s| pattern(s, to));
                seq.back.iter_mut().for_each(|s| pattern(s, to));
            }
            PatternKind::Labelled(_, s) => pattern(s, to),
            _ => {}
        }
    }
    fn expr(e: &mut ast::Expr, to: &std::collections::HashMap<String, String>) {
        e.walk_mut(&mut |e| match &mut e.kind {
            ExprKind::Ctor(n, _) | ExprKind::StructLit(n, _) => name(n, to),
            ExprKind::Lambda { params, ret, .. } => {
                params
                    .iter_mut()
                    .flat_map(|p| &mut p.1)
                    .for_each(|t| ty(t, to));
                if let Some(r) = ret {
                    ty(r, to);
                }
            }
            ExprKind::Block(b) | ExprKind::While(_, _, b) | ExprKind::If(_, b, _) => {
                for s in &mut b.stmts {
                    if let Stmt::Let { ty: Some(t), .. } = s {
                        ty(t, to);
                    }
                }
            }
            ExprKind::Match(_, arms) => arms.iter_mut().for_each(|a| pattern(&mut a.pat, to)),
            ExprKind::For(p, _, b) => {
                pattern(p, to);
                for s in &mut b.stmts {
                    if let Stmt::Let { ty: Some(t), .. } = s {
                        ty(t, to);
                    }
                }
            }
            _ => {}
        });
    }
    fn func(f: &mut ast::FnDecl, to: &std::collections::HashMap<String, String>) {
        if let Some((owner, method)) = f.name.split_once('.')
            && let Some(new) = to.get(owner)
        {
            f.name = format!("{new}.{method}");
        }
        f.params.iter_mut().for_each(|p| ty(&mut p.ty, to));
        if let Some(r) = &mut f.ret {
            ty(r, to);
        }
        if let Some(o) = &mut f.owner {
            ty(&mut o.self_ty, to);
        }
        f.contracts.iter_mut().for_each(|c| expr(&mut c.expr, to));
        expr(&mut f.body, to);
    }
    match item {
        ast::Item::Fn(f) => func(f, to),
        ast::Item::Struct(s) => {
            name(&mut s.name, to);
            s.fields.iter_mut().for_each(|f| ty(&mut f.ty, to));
        }
        ast::Item::Enum(e) => {
            name(&mut e.name, to);
            for v in &mut e.variants {
                name(&mut v.name, to);
                v.fields.iter_mut().for_each(|(_, t)| ty(t, to));
            }
        }
        ast::Item::Trait(t) => t.methods.iter_mut().for_each(|m| func(m, to)),
        ast::Item::Impl(i) => ty(&mut i.self_ty, to),
        ast::Item::Capability(_) => {}
    }
}

/// Adds the names `item` refers to: types, traits, functions and
/// constructors. A method call `x.len()` may call `list_len` or
/// `string_len`, and an operator may call a trait's method, so those count.
fn item_refs(item: &ast::Item, names: &mut std::collections::HashSet<String>) {
    use ast::{ExprKind, Stmt, TypeExpr};
    fn ty(t: &TypeExpr, names: &mut std::collections::HashSet<String>) {
        match t {
            TypeExpr::Named(n, args, _) => {
                names.insert(n.clone());
                args.iter().for_each(|a| ty(a, names));
            }
            TypeExpr::Unit(_) => {}
            TypeExpr::Fn { params, ret, .. } => {
                params.iter().for_each(|p| ty(p, names));
                if let Some(r) = ret {
                    ty(r, names);
                }
            }
        }
    }
    fn pattern(p: &ast::Pattern, names: &mut std::collections::HashSet<String>) {
        match &p.kind {
            ast::PatternKind::Ctor(n, args) => {
                names.insert(n.clone());
                args.iter().for_each(|a| pattern(a, names));
            }
            ast::PatternKind::Struct(n, fields) => {
                names.insert(n.clone());
                fields.iter().for_each(|(_, a, _)| pattern(a, names));
            }
            ast::PatternKind::Seq(seq) => {
                seq.front.iter().for_each(|a| pattern(a, names));
                seq.back.iter().for_each(|a| pattern(a, names));
            }
            ast::PatternKind::Labelled(_, a) => pattern(a, names),
            _ => {}
        }
    }
    fn block(b: &ast::Block, names: &mut std::collections::HashSet<String>) {
        for s in &b.stmts {
            if let Stmt::Let { ty: Some(t), .. } = s {
                ty(t, names);
            }
        }
    }
    let expr = |e: &ast::Expr, names: &mut std::collections::HashSet<String>| {
        budget::walk(e, &mut |e| match &e.kind {
            ExprKind::Var(n) | ExprKind::Call(n, _) | ExprKind::Spawn(n, _) => {
                names.insert(n.clone());
            }
            ExprKind::Ctor(n, _) | ExprKind::StructLit(n, _) => {
                names.insert(n.clone());
            }
            // `Cons(a, Cons(b, Nil))`.
            ExprKind::List(items) => {
                names.insert("Nil".to_string());
                if !items.is_empty() {
                    names.insert("Cons".to_string());
                }
            }
            ExprKind::Method(_, m, _) => {
                for prefix in [
                    "int", "float", "float32", "char", "string", "array", "bytes", "list",
                    "option", "result",
                ] {
                    names.insert(format!("{prefix}_{m}"));
                }
                // `Array.filled(n, x)` and `Bytes.filled(n, x)`.
                if m == "filled" {
                    names.insert("filled_array".to_string());
                    names.insert("filled_bytes".to_string());
                }
            }
            ExprKind::Binary(op, _, _) => {
                use ast::BinOp::*;
                match op {
                    Eq | Ne => names.insert("Eq".to_string()),
                    Lt | Le | Gt | Ge => names.insert("Ord".to_string()),
                    _ => false,
                };
            }
            ExprKind::Template(_) => {
                names.insert("Show".to_string());
            }
            ExprKind::Lambda { params, ret, .. } => {
                params.iter().flat_map(|p| &p.1).for_each(|t| ty(t, names));
                if let Some(r) = ret {
                    ty(r, names);
                }
            }
            ExprKind::Match(_, arms) => arms.iter().for_each(|a| pattern(&a.pat, names)),
            ExprKind::Block(b) | ExprKind::While(_, _, b) => block(b, names),
            // A `for` loop needs no names of its own: the list, map or range
            // it walks comes from something that names its type.
            ExprKind::For(p, _, b) => {
                pattern(p, names);
                block(b, names);
            }
            ExprKind::If(_, b, _) => block(b, names),
            _ => {}
        });
    };
    let func = |f: &ast::FnDecl, names: &mut std::collections::HashSet<String>| {
        f.params.iter().for_each(|p| ty(&p.ty, names));
        if let Some(r) = &f.ret {
            ty(r, names);
        }
        for b in f.bounds.iter().flatten() {
            names.insert(b.name.clone());
            b.args.iter().for_each(|a| ty(a, names));
        }
        if let Some(o) = &f.owner {
            ty(&o.self_ty, names);
            if let Some((t, _)) = &o.trait_name {
                names.insert(t.clone());
            }
        }
        f.contracts.iter().for_each(|c| expr(&c.expr, names));
        expr(&f.body, names);
    };
    match item {
        ast::Item::Fn(f) => func(f, names),
        ast::Item::Struct(s) => s.fields.iter().for_each(|f| ty(&f.ty, names)),
        ast::Item::Enum(e) => e
            .variants
            .iter()
            .flat_map(|v| &v.fields)
            .for_each(|(_, t)| ty(t, names)),
        ast::Item::Trait(t) => t.methods.iter().for_each(|m| func(m, names)),
        ast::Item::Capability(_) => {}
        ast::Item::Impl(i) => {
            ty(&i.self_ty, names);
            for b in i.trait_ref.iter().chain(i.bounds.iter().flatten()) {
                names.insert(b.name.clone());
                b.args.iter().for_each(|a| ty(a, names));
            }
        }
    }
    // A type's own name and `Self` are not dependencies.
    for n in item_names(item) {
        names.remove(n);
    }
    names.remove("Self");
}

/// Compiles source code into a WebAssembly binary module.
pub fn compile(src: &str) -> Result<Vec<u8>, CompileError> {
    on_compiler_stack(|| Ok(generate(&check_to_compile(src, Mode::Build)?)))
}

/// Compiles source code together with its `test` blocks.
pub fn compile_tests(src: &str) -> Result<Vec<u8>, CompileError> {
    on_compiler_stack(|| Ok(generate_tests(&check_to_compile(src, Mode::Test)?)))
}

/// Compiles source code together with its `bench` blocks.
pub fn compile_benches(src: &str) -> Result<Vec<u8>, CompileError> {
    on_compiler_stack(|| Ok(generate_benches(&check_to_compile(src, Mode::Bench)?)))
}

/// [`check_mode`] for a program about to be compiled: the checks of the
/// standard packages that the verifier proves are left out
/// ([`std_proofs`]). Not for the verifier, which needs them.
pub fn check_to_compile(src: &str, mode: Mode) -> Result<typeck::TProgram, CompileError> {
    check_with_before(src, mode, |p| {
        std_proofs::apply(p);
    })
}

/// [`check_mode`], letting `before` change the typed program before the
/// Perceus pass, as [`check_path_with`] does.
pub fn check_with_before(
    src: &str,
    mode: Mode,
    before: impl FnOnce(&mut typeck::TProgram) + Send,
) -> Result<typeck::TProgram, CompileError> {
    on_compiler_stack(|| {
        let tokens = lexer::lex(src)?;
        let mut program = parser::parse(tokens, src)?;
        if program.imports.is_empty() {
            derived::resolve(&mut program.items)?;
            return check_program_with(program, mode, &[], Default::default(), before);
        }
        let mut files = Vec::new();
        let program = package::load_text_into(src, &mut files)?;
        check_program_with(program, mode, &files, Default::default(), before)
    })
}

/// [`check_mode`] of a program given as text, with `edit` applied to its
/// syntax tree before type checking: how `ayu test --mutate` writes its
/// `?mutant(k)` sites, which a program cannot spell.
pub fn check_edited(
    src: &str,
    mode: Mode,
    edit: impl FnOnce(&mut ast::Program) + Send,
) -> Result<typeck::TProgram, CompileError> {
    on_compiler_stack(|| {
        let tokens = lexer::lex(src)?;
        let mut program = parser::parse(tokens, src)?;
        if program.imports.is_empty() {
            edit(&mut program);
            derived::resolve(&mut program.items)?;
            return check_program(program, mode, &[], Default::default());
        }
        let mut files = Vec::new();
        let mut program = package::load_text_into(src, &mut files)?;
        edit(&mut program);
        check_program(program, mode, &files, Default::default())
    })
}

/// [`check_path_with`] with `edit` applied to the loaded syntax tree
/// before type checking, given the files it was read from (indexed by
/// [`error::Span::file`]): how `ayu test --mutate` writes its `?mutant(k)`
/// sites into a package.
pub fn check_path_planted(
    path: &std::path::Path,
    mode: Mode,
    files: &mut Vec<std::path::PathBuf>,
    edit: impl FnOnce(&mut ast::Program, &[std::path::PathBuf]) + Send,
    before: impl FnOnce(&mut typeck::TProgram) + Send,
) -> Result<typeck::TProgram, CompileError> {
    on_compiler_stack(|| {
        let (mut program, versions) =
            phase("load and parse", || package::load_versioned(path, files))?;
        edit(&mut program, files);
        check_program_with(program, mode, files, versions, before)
    })
}

/// Generates a module for `ayu bench`: without trace points, which would
/// be measured too.
pub fn generate_benches(typed: &typeck::TProgram) -> Vec<u8> {
    generate_with(
        typed,
        codegen::Options {
            trace: false,
            ..codegen::Options::default()
        },
    )
}

/// Generates a test build: threads run under the deterministic scheduler.
pub fn generate_tests(typed: &typeck::TProgram) -> Vec<u8> {
    generate_with(
        typed,
        codegen::Options {
            sched: true,
            ..codegen::Options::default()
        },
    )
}

/// Emits the WebAssembly module for a checked program, with trace points.
pub fn generate(typed: &typeck::TProgram) -> Vec<u8> {
    generate_with(typed, codegen::Options::default())
}

/// Emits the WebAssembly module for a checked program.
pub fn generate_with(typed: &typeck::TProgram, options: codegen::Options) -> Vec<u8> {
    let wasm = on_compiler_stack(|| phase("codegen", || codegen::generate(typed, options)));
    // In every build, not only a debug one: an invalid module would
    // otherwise fail later, where it is loaded, far from its cause.
    if let Err(e) = phase("validate", || wasmparser::validate(&wasm)) {
        panic!("internal error: the compiler produced an invalid module (a bug in Ayu): {e}");
    }
    wasm
}
