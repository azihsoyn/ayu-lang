//! Ayu: a statically typed, functional language that compiles to WebAssembly.
//!
//! Pipeline: source -> [`lexer`] -> [`parser`] -> [`typeck`] -> [`codegen`] -> `.wasm`

pub mod ast;
pub mod caps;
pub mod codegen;
pub mod effects;
pub mod error;
pub mod holes;
pub mod lexer;
pub mod parser;
pub mod runtime;
pub mod typeck;
pub mod types;

pub use error::CompileError;

/// Parses and type-checks source code.
pub fn check(src: &str) -> Result<typeck::TProgram, CompileError> {
    let tokens = lexer::lex(src)?;
    let program = parser::parse(tokens, src)?;
    typeck::check(&program)
}

/// Compiles source code into a WebAssembly binary module.
pub fn compile(src: &str) -> Result<Vec<u8>, CompileError> {
    Ok(generate(&check(src)?))
}

/// Emits the WebAssembly module for a checked program.
pub fn generate(typed: &typeck::TProgram) -> Vec<u8> {
    let wasm = codegen::generate(typed);
    debug_assert!(
        wasmparser::validate(&wasm).is_ok(),
        "generated module failed validation"
    );
    wasm
}
