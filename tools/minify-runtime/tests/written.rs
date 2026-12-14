//! The files in `src/web` are what this tool writes now.

#[test]
fn the_minified_runtimes_are_up_to_date() {
    let (whole, lean) = ayu_minify_runtime::runtimes();
    assert!(
        whole == ayu::web::RUNTIME_MIN && lean == ayu::web::RUNTIME_LEAN_MIN,
        "src/web/ayu.min.js or ayu.lean.min.js is not what oxc makes of ayu.js: run `cargo run -p ayu-minify-runtime`"
    );
}
