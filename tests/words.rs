//! The lists of words and type names the compiler exposes for editors
//! (`lexer::KEYWORDS`, `parser::RESERVED`, `parser::CONTEXTUAL`,
//! `typeck::BUILT_IN_TYPES`) are the ones it uses.

use std::collections::BTreeSet;

/// The words the parser compares a name with: `w == "impl"`,
/// `word(self, "pick")`.
fn parser_words() -> BTreeSet<String> {
    let source = std::fs::read_to_string("src/parser.rs").unwrap();
    let mut out = BTreeSet::new();
    for open in ["w == \"", "word(self, \""] {
        let mut rest = source.as_str();
        while let Some(at) = rest.find(open) {
            rest = &rest[at + open.len()..];
            let word = &rest[..rest.find('"').unwrap()];
            if !word.is_empty() && word.chars().all(|c| c.is_ascii_lowercase() || c == '_') {
                out.insert(word.to_string());
            }
        }
    }
    out
}

#[test]
fn the_parser_s_words_are_listed() {
    let listed: BTreeSet<String> = ayu::parser::RESERVED
        .iter()
        .chain(ayu::parser::CONTEXTUAL.iter())
        .map(|w| w.to_string())
        .collect();
    // A word compared through a variable (`w == word`) comes from a list,
    // and the only one is `TYPE_MODIFIERS`.
    let source = std::fs::read_to_string("src/parser.rs").unwrap();
    assert_eq!(
        source.matches("w == word").count(),
        1,
        "a word compared through a variable"
    );
    let mut found = parser_words();
    found.extend(ayu::parser::TYPE_MODIFIERS.iter().map(|w| w.to_string()));
    assert_eq!(
        found, listed,
        "parser::RESERVED and parser::CONTEXTUAL should be the words src/parser.rs compares names with"
    );
}

#[test]
fn keywords_are_not_names() {
    for w in ayu::lexer::KEYWORDS {
        if ["true", "false"].contains(&w) {
            continue;
        }
        let source = format!("fn f() -> Int {{\n  let {w} = 1\n  1\n}}\n");
        assert!(ayu::check(&source).is_err(), "`{w}` was taken as a name");
    }
}

#[test]
fn built_in_types_cannot_be_declared() {
    for t in ayu::typeck::BUILT_IN_TYPES {
        let source = format!("struct {t} {{ x: Int }}\n");
        let err = ayu::check(&source)
            .err()
            .map(|e| e.to_string())
            .unwrap_or_default();
        assert!(err.contains("is built in"), "struct {t}: {err}");
    }
}
