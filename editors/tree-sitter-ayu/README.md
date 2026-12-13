# tree-sitter-ayu

Ayu for [tree-sitter](https://tree-sitter.github.io/), for colouring code in the editors
and viewers that use it.

The grammar reads a file as the lexer does: tokens, with what is between brackets nested.
It does not know declarations and expressions, so a file that does not compile yet is
still coloured, and syntax added to the language needs no change here unless it adds a
keyword or a kind of literal. What a name is (a function, a word that is a keyword only
in its place, such as `as` or `derives`) is told by its neighbours, in
[queries/highlights.scm](queries/highlights.scm), where a node gets one capture at most.

## Using it

From Rust, copy `Cargo.toml`, `bindings/`, `src/` and `queries/` into the project and depend
on the copy. Cargo cannot take the crate as a git dependency: this repository's objects are
SHA-256, which cargo does not fetch.

```toml
[dependencies]
tree-sitter-ayu = { path = "vendor/tree-sitter-ayu" }
```

```rust
let mut parser = tree_sitter::Parser::new();
parser.set_language(&tree_sitter_ayu::LANGUAGE.into()).unwrap();
let query = tree_sitter::Query::new(
    &tree_sitter_ayu::LANGUAGE.into(),
    tree_sitter_ayu::HIGHLIGHTS_QUERY,
);
```

## Changing it

`src/` is generated from `grammar.js` and is checked in, so that a build needs only a C
compiler:

```sh
cargo install tree-sitter-cli --locked
tree-sitter generate
cargo test
```

A reserved word (SPEC §3) added to the language is added to `_keyword` in `grammar.js`
and to the list in `queries/highlights.scm`. The crate is not a member of the compiler's
workspace: `cargo test` at the repository's root does not build it.
