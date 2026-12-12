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
