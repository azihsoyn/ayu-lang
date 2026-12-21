//! What the tests of the range analysis (`src/range.rs`) share: a program
//! built with the analysis and without it (`AYU_NO_RANGE=1`), and what a call
//! of either gives, so that a test can require the two to agree.

#![allow(dead_code)]

use ayu::runtime::{RunOptions, Runner};

/// Builds `src` without trace points, with or without the range analysis.
pub fn build(src: &str, ranges: bool) -> Vec<u8> {
    build_in(src, ayu::Mode::Build, ranges)
}

/// The same in `mode`: [`ayu::Mode::Test`] keeps the program's tests.
pub fn build_in(src: &str, mode: ayu::Mode, ranges: bool) -> Vec<u8> {
    let program =
        ayu::check_mode(src, mode).unwrap_or_else(|e| panic!("compile error: {e}\n{src}"));
    let options = ayu::codegen::Options {
        trace: false,
        ..Default::default()
    };
    let wasm = if ranges {
        ayu::codegen::generate(&program, options)
    } else {
        ayu::codegen::generate_without_ranges(&program, options)
    };
    wasmparser::validate(&wasm).expect("generated module must validate");
    wasm
}

/// What a call gives: its value, or the failure's text.
pub fn outcome(runner: &Runner, name: &str, args: &[i64]) -> Result<Option<i64>, String> {
    runner
        .call(name, args, RunOptions::default())
        .map(|(v, _)| v)
        .map_err(|e| e.to_string())
}
