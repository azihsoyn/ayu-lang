//! The files in `src/web` are what this tool writes now.

#[test]
fn the_minified_runtimes_are_up_to_date() {
    let kept = [
        ayu::web::RUNTIME_MIN,
        ayu::web::RUNTIME_NO_JOBS_MIN,
        ayu::web::RUNTIME_LEAN_MIN,
    ];
    assert!(
        ayu_minify_runtime::runtimes().map(|(_, text)| text) == kept,
        "a src/web/ayu*.min.js is not what oxc makes of ayu.js: run `cargo run -p ayu-minify-runtime`"
    );
}
