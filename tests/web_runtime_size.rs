//! The runtime a web build ships is `web/ayu.js` without its comments and
//! indentation: it must not fall back to the whole file (which it does when
//! it meets what it cannot strip line by line).

#[test]
fn the_shipped_runtime_is_stripped() {
    let full = ayu::web::RUNTIME;
    let shipped = ayu::web::shipped(full);
    assert!(
        shipped.len() * 10 < full.len() * 7,
        "the shipped runtime is {} bytes of {}: something in web/ayu.js stops it being stripped (a template literal over several lines?)",
        shipped.len(),
        full.len()
    );
    assert!(!shipped.contains("\n//") && !shipped.contains("/**"));
}

#[test]
fn a_template_literal_over_lines_is_kept_as_it_is() {
    let src = "// a comment\nconst a = `one\n  // not a comment\ntwo`;\n";
    assert_eq!(ayu::web::shipped(src), src);
    assert_eq!(
        ayu::web::shipped("  /** doc */\n  let x = 1; // why\n\n"),
        "let x = 1; // why\n"
    );
}

// A page loads the runtime minified, as `tools/minify-runtime` wrote it from
// `web/ayu.js`: after a change to that, it is written again.
#[test]
fn the_minified_runtimes_are_made_from_this_runtime() {
    let head = ayu::web::made_from(ayu::web::RUNTIME);
    for (name, min) in [
        ("ayu.min.js", ayu::web::RUNTIME_MIN),
        ("ayu.nojobs.min.js", ayu::web::RUNTIME_NO_JOBS_MIN),
        ("ayu.lean.min.js", ayu::web::RUNTIME_LEAN_MIN),
    ] {
        assert!(
            min.lines().next() == Some(head.as_str()),
            "src/web/{name} was made from another ayu.js: run `cargo run -p ayu-minify-runtime`"
        );
        assert!(
            min.len() * 2 < ayu::web::RUNTIME.len(),
            "src/web/{name} is not minified"
        );
    }
}
