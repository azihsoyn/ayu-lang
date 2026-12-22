//! The web runtime as pages load it: `src/web/ayu.js` minified by oxc, whole,
//! without what runs jobs (`ayu::web::without_jobs`) and lean (without what an app whose page the compiler derived, and that
//! gives no commands and listens to nothing, never asks for: see
//! `ayu::web::lean`).

use oxc_allocator::Allocator;
use oxc_codegen::{Codegen, CodegenOptions};
use oxc_minifier::{CompressOptions, MangleOptions, Minifier, MinifierOptions};
use oxc_parser::Parser;
use oxc_span::SourceType;

/// `src` (an ES module) minified: names inside it shortened, its exports
/// kept.
pub fn minify(src: &str) -> String {
    let allocator = Allocator::default();
    let parsed = Parser::new(&allocator, src, SourceType::mjs()).parse();
    assert!(
        parsed.diagnostics.is_empty(),
        "ayu.js does not parse: {:?}",
        parsed.diagnostics
    );
    let mut program = parsed.program;
    let options = MinifierOptions {
        mangle: Some(MangleOptions::default()),
        compress: Some(CompressOptions::default()),
        ..MinifierOptions::default()
    };
    let minified = Minifier::new(options).minify(&allocator, &mut program);
    Codegen::new()
        .with_options(CodegenOptions::minify())
        .with_scoping(minified.scoping)
        .build(&program)
        .code
}

/// The files of `src/web`, as they are written: the name and the text of
/// each, whose first line says what it was made from (`ayu::web::made_from`).
pub fn runtimes() -> [(&'static str, String); 3] {
    let src = ayu::web::RUNTIME;
    let head = ayu::web::made_from(src);
    let made = |src: &str| format!("{head}\n{}", minify(src));
    [
        ("ayu.min.js", made(src)),
        ("ayu.nojobs.min.js", made(&ayu::web::without_jobs(src))),
        ("ayu.lean.min.js", made(&ayu::web::lean(src))),
    ]
}
