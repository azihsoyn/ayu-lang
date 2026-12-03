//! Ayu: a statically typed, functional language that compiles to WebAssembly.
//!
//! Pipeline: source -> [`lexer`] -> [`parser`] -> [`typeck`] -> [`codegen`] -> `.wasm`

pub mod ast;
pub mod budget;
pub mod caps;
pub mod codegen;
pub mod derive;
pub mod effects;
pub mod error;
pub mod holes;
pub mod json;
pub mod lexer;
pub mod module;
pub mod package;
pub mod parser;
pub mod perceus;
pub mod replay;
pub mod runtime;
pub mod sched;
pub mod trace;
pub mod typeck;
pub mod types;
pub mod web;

pub use error::CompileError;

/// Whether `test` blocks are part of the program.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Mode {
    /// A normal build: tests are left out entirely.
    Build,
    /// `ayu test` and `ayu check`: tests are checked, and exported as `test:<name>`.
    Test,
}

/// Parses and type-checks source code, without its tests.
pub fn check(src: &str) -> Result<typeck::TProgram, CompileError> {
    check_mode(src, Mode::Build)
}

/// Parses and type-checks source code. A program given as text cannot
/// import packages; see [`check_path`].
pub fn check_mode(src: &str, mode: Mode) -> Result<typeck::TProgram, CompileError> {
    let tokens = lexer::lex(src)?;
    let program = parser::parse(tokens, src)?;
    if let Some(import) = program.imports.first() {
        return Err(CompileError::new(
            import.span,
            "a program given as text cannot import packages; compile its file or directory",
        ));
    }
    check_program(program, mode)
}

/// Loads the program at `path` (a file, or a directory: the main package)
/// with the packages it imports, and type-checks it. `files` receives the
/// source files, indexed by [`error::Span::file`]; see [`package::describe`].
pub fn check_path(
    path: &std::path::Path,
    mode: Mode,
    files: &mut Vec<std::path::PathBuf>,
) -> Result<typeck::TProgram, CompileError> {
    let program = phase("load and parse", || package::load(path, files))?;
    check_program(program, mode)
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

/// Type-checks a loaded program.
fn check_program(mut program: ast::Program, mode: Mode) -> Result<typeck::TProgram, CompileError> {
    add_prelude(&mut program);
    let mut seen = std::collections::HashMap::new();
    for item in &program.items {
        if let ast::Item::Fn(f) = item
            && let Some(name) = &f.test
            && let Some(first) = seen.insert(name.clone(), f.span)
        {
            return Err(CompileError::new(
                f.span,
                format!(
                    "there is already a test named {name:?} (line {})",
                    first.line
                ),
            ));
        }
    }
    if mode == Mode::Build {
        program
            .items
            .retain(|item| !matches!(item, ast::Item::Fn(f) if f.test.is_some()));
    }
    let mut typed = phase("type check", || typeck::check(&program))?;
    phase("perceus", || perceus::optimize(&mut typed));
    Ok(typed)
}

/// The prelude, written in Ayu (`List` and the methods of built-in types).
pub const PRELUDE: &str = include_str!("prelude.ayu");

/// The names an item defines: its own, and its constructors.
fn item_names(item: &ast::Item) -> Vec<&str> {
    match item {
        ast::Item::Fn(f) => vec![f.name.as_str()],
        ast::Item::Struct(s) => vec![s.name.as_str()],
        ast::Item::Enum(e) => std::iter::once(e.name.as_str())
            .chain(e.variants.iter().map(|v| v.name.as_str()))
            .collect(),
        ast::Item::Trait(t) => vec![t.name.as_str()],
        ast::Item::Impl(_) => Vec::new(),
    }
}

/// Adds the prelude's items. A function of the program replaces the
/// prelude's function of the same name (its own `args`, say), unless the
/// prelude itself uses that function or it implements a method. If the
/// program defines a type or constructor of the prelude (its own `List`), or
/// such a function, the prelude is left out and the program's definitions
/// are used throughout.
fn add_prelude(program: &mut ast::Program) {
    let tokens = lexer::lex(PRELUDE).expect("the prelude lexes");
    let prelude = parser::parse(tokens, PRELUDE).expect("the prelude parses");
    let ours: std::collections::HashSet<&str> = program.items.iter().flat_map(item_names).collect();
    // Names the prelude refers to itself.
    let mut used = std::collections::HashSet::new();
    for item in &prelude.items {
        if let ast::Item::Fn(f) = item {
            budget::walk(&f.body, &mut |e| {
                if let ast::ExprKind::Call(n, _) | ast::ExprKind::Var(n) = &e.kind {
                    used.insert(n.clone());
                }
            });
        }
    }
    let method = |n: &str| {
        ["list_", "string_", "float_", "int_", "char_", "dd_"]
            .iter()
            .any(|p| n.starts_with(p))
    };
    let replaceable = |item: &ast::Item| match item {
        ast::Item::Fn(f) => !used.contains(&f.name) && !method(&f.name),
        _ => false,
    };
    let clash = |item: &ast::Item| item_names(item).iter().any(|n| ours.contains(n));
    if prelude.items.iter().any(|i| clash(i) && !replaceable(i)) {
        return;
    }
    let keep: Vec<ast::Item> = prelude
        .items
        .iter()
        .filter(|i| !clash(i))
        .cloned()
        .collect();
    for mut item in keep {
        if let ast::Item::Fn(f) = &mut item {
            f.prelude = true;
        }
        program.items.push(item);
    }
}

/// Compiles source code into a WebAssembly binary module.
pub fn compile(src: &str) -> Result<Vec<u8>, CompileError> {
    Ok(generate(&check(src)?))
}

/// Compiles source code together with its `test` blocks.
pub fn compile_tests(src: &str) -> Result<Vec<u8>, CompileError> {
    Ok(generate_tests(&check_mode(src, Mode::Test)?))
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
    let wasm = phase("codegen", || codegen::generate(typed, options));
    debug_assert!(
        wasmparser::validate(&wasm).is_ok(),
        "generated module failed validation"
    );
    wasm
}
