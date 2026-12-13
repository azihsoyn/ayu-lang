//! Ayu for [tree-sitter](https://tree-sitter.github.io/), for colouring.
//!
//! ```
//! let mut parser = tree_sitter::Parser::new();
//! parser.set_language(&tree_sitter_ayu::LANGUAGE.into()).unwrap();
//! let tree = parser.parse("pub fn main() with Stdio { print(1) }", None).unwrap();
//! assert!(!tree.root_node().has_error());
//! ```

use tree_sitter_language::LanguageFn;

extern "C" {
    fn tree_sitter_ayu() -> *const ();
}

/// The grammar.
pub const LANGUAGE: LanguageFn = unsafe { LanguageFn::from_raw(tree_sitter_ayu) };

/// The kinds of node the grammar gives.
pub const NODE_TYPES: &str = include_str!("../../src/node-types.json");

/// The query that says which node is coloured as what.
pub const HIGHLIGHTS_QUERY: &str = include_str!("../../queries/highlights.scm");

#[cfg(test)]
mod tests {
    use tree_sitter::{Parser, Query, QueryCursor, StreamingIterator};

    fn parse(source: &str) -> tree_sitter::Tree {
        let mut parser = Parser::new();
        parser.set_language(&super::LANGUAGE.into()).unwrap();
        parser.parse(source, None).unwrap()
    }

    /// What each piece of `source` is coloured as, as `text:capture`.
    fn colours(source: &str) -> Vec<String> {
        let tree = parse(source);
        let query = Query::new(&super::LANGUAGE.into(), super::HIGHLIGHTS_QUERY).unwrap();
        let mut cursor = QueryCursor::new();
        let mut matches = cursor.matches(&query, tree.root_node(), source.as_bytes());
        let mut out = Vec::new();
        while let Some(m) = matches.next() {
            for c in m.captures {
                let name = query.capture_names()[c.index as usize];
                out.push((
                    c.node.start_byte(),
                    format!("{}:{name}", &source[c.node.byte_range()]),
                ));
            }
        }
        out.sort();
        out.into_iter().map(|(_, s)| s).collect()
    }

    #[test]
    fn a_function_is_coloured() {
        assert_eq!(
            colours("pub fn get(id: Int) -> User with Db {\n  find(id)? // one\n}"),
            [
                "pub:keyword",
                "fn:keyword",
                "get:function",
                "Int:type",
                "->:operator",
                "User:type",
                "with:keyword",
                "Db:type",
                "find:function",
                "?:operator",
                "// one:comment",
            ]
        );
    }

    #[test]
    fn a_string_is_coloured_around_what_it_holds() {
        assert_eq!(
            colours(r#"t"a\n ${x.len() + 1} $ b""#),
            [
                "t\":string",
                "a:string",
                "\\n:string.escape",
                " :string",
                "${:punctuation.special",
                "len:function",
                "+:operator",
                "1:number",
                "}:punctuation.special",
                " :string",
                "$:string",
                " b:string",
                "\":string",
            ]
        );
    }

    #[test]
    fn a_reserved_word_is_a_keyword_and_as_only_in_its_place() {
        assert_eq!(
            colours(
                "import \"std/http\" as web\ntest \"adds\" { let as = 1 }\nimpl Show for P {}"
            ),
            [
                "import:keyword",
                "\":string",
                "std/http:string",
                "\":string",
                "as:keyword",
                "test:keyword",
                "\":string",
                "adds:string",
                "\":string",
                "let:keyword",
                "=:operator",
                "1:number",
                "impl:keyword",
                "Show:type",
                "for:keyword",
                "P:type",
            ]
        );
    }

    #[test]
    fn no_node_has_two_colours() {
        // A viewer that paints captures in the order it gets them shows the
        // one or the other by chance.
        let source = include_str!("../../../vscode/test/sample.ayu");
        let tree = parse(source);
        let query = Query::new(&super::LANGUAGE.into(), super::HIGHLIGHTS_QUERY).unwrap();
        let mut cursor = QueryCursor::new();
        let mut matches = cursor.matches(&query, tree.root_node(), source.as_bytes());
        let mut seen = std::collections::HashMap::new();
        while let Some(m) = matches.next() {
            for c in m.captures {
                let name = query.capture_names()[c.index as usize];
                if let Some(other) = seen.insert(c.node.byte_range(), name) {
                    assert_eq!(other, name, "{:?}", &source[c.node.byte_range()]);
                }
            }
        }
        assert!(seen.len() > 50);
    }

    #[test]
    fn the_repository_s_ayu_parses() {
        // The grammar is the lexer's tokens: code the compiler accepts has
        // no errors here either.
        let source = include_str!("../../../vscode/test/sample.ayu");
        assert!(!parse(source).root_node().has_error());
    }

    #[test]
    fn half_written_code_is_still_coloured() {
        let got = colours("fn f( {\n  let x = \"open\n");
        assert!(got.contains(&"fn:keyword".to_string()), "{got:?}");
        assert!(got.contains(&"let:keyword".to_string()), "{got:?}");
    }
}
