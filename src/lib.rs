//! Ayu: a statically typed, functional language that compiles to WebAssembly.
//!
//! Pipeline: source -> [`lexer`] -> [`parser`] -> [`typeck`] -> [`codegen`] -> `.wasm`

pub mod ast;
pub mod caps;
pub mod codegen;
pub mod effects;
pub mod error;
pub mod holes;
pub mod json;
pub mod lexer;
pub mod parser;
pub mod runtime;
pub mod sched;
pub mod trace;
pub mod typeck;
pub mod types;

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

/// Parses and type-checks source code.
pub fn check_mode(src: &str, mode: Mode) -> Result<typeck::TProgram, CompileError> {
    let tokens = lexer::lex(src)?;
    let mut program = parser::parse(tokens, src)?;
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
    typeck::check(&program)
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
    let wasm = codegen::generate(typed, options);
    debug_assert!(
        wasmparser::validate(&wasm).is_ok(),
        "generated module failed validation"
    );
    wasm
}
