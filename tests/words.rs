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

/// `select`, `where`, `in`, `with` and `else` are names right after a `.` or `fn` (SPEC §3), and
/// themselves everywhere else.
#[test]
fn select_where_in_with_and_else_are_names_after_a_dot_and_fn() {
    let source = r#"
struct Query { text: String }
fn from(table: String) -> Query = Query { text: table }
impl Query {
  fn select(self, what: String) -> Query = Query { text: "select ${what} from ${self.text}" }
  fn where(self, n: Int where n > 0) -> Query = Query { text: "${self.text} where ${n}" }
  fn in(self, all: Array[String]) -> Bool {
    for text in all {
      if text == self.text {
        return true
      }
    }
    false
  }
  fn with[e](self, f: fn(Query) -> Query with e) -> Query with e = f(self)
  fn else(self, n: Int) -> Int = if n > 1 { n } else { self.size() }
  fn size(self) -> Int where result > 0 = self.text.len() + 1
}
fn received(c: Chan[Int]) -> Int with Spawn {
  select {
    let n = c.recv() => n
  }
}
pub fn main() -> Int {
  let q = from("orders")
    .select("id")
    .where(1)
  for n in [1, 2] { if q.in(["${n}"]) { return n } }
  for found in [q].map(fn(one) { one.in(["a"]) }) { if found { return 3 } }
  let m = if q.else(1) > 2 { q.else(2) } else { q
    .else(3) }
  q.with(fn(q) { q.where(m) }).size()
}
"#;
    assert_eq!(
        ayu::check(source).err().map(|e| e.to_string()),
        None,
        "declared, called, called on a line of its own, and as keywords"
    );
    let laid_out = ayu::fmt::format(source).unwrap();
    assert!(
        laid_out.contains("\n    .select(\"id\")\n    .where(1)\n"),
        "{laid_out}"
    );
    assert_eq!(ayu::fmt::format(&laid_out).unwrap(), laid_out);
}

/// Only those five, and only there.
#[test]
fn the_other_keywords_are_not_names_after_a_dot() {
    for w in ayu::lexer::KEYWORDS {
        let names = ayu::lexer::NAMES_AFTER.contains(&w);
        for source in [
            format!("struct S {{ x: Int }}\nimpl S {{\n  fn {w}(self) -> Int = 1\n}}\n"),
            format!(
                "struct S {{ x: Int }}\nimpl S {{\n  fn y(self) -> Int = 1\n}}\nfn f(s: S) -> Int = s.{w}()\n"
            ),
        ] {
            let error = ayu::check(&source)
                .err()
                .map(|e| e.to_string())
                .unwrap_or_default();
            assert_eq!(
                error.contains("expected"),
                !names,
                "`{w}` in {source}: {error}"
            );
        }
    }
    // A line still being written does not take the next one's word.
    let error = ayu::check("fn f(xs: Array[Int]) {\n  for x in xs.\n  in {}\n}\n")
        .err()
        .unwrap()
        .to_string();
    assert!(error.contains("found 'in'"), "{error}");
    let error = ayu::check(
        "fn f(c: Chan[Int], x: Int) -> Int with Spawn {\n  x.\n  select {\n    let n = c.recv() => 1\n  }\n}\n",
    )
    .err()
    .unwrap()
    .to_string();
    assert!(error.contains("found 'select'"), "{error}");
    // Where nothing is before it, it is the one that waits for channels.
    let error = ayu::check("fn f() -> Int = select(1)\n")
        .err()
        .unwrap()
        .to_string();
    assert!(error.contains("found '('"), "{error}");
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
