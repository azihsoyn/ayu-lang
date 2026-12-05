# For agents working on Ayu

Ayu is a programming language that compiles to WebAssembly. The compiler is written in Rust.

## Where things are

| To learn | Read |
| --- | --- |
| The language, its design and what is implemented | [SPEC.md](SPEC.md): one file, meant to fit in a context window |
| What works today, with commands to try | [README.md](README.md) |
| Ayu code | [examples/](examples), [src/prelude.ayu](src/prelude.ayu) (the standard library written in Ayu), and [selfhost/](selfhost) (the compiler's stages written in Ayu) |
| Tools built on Ayu that are not part of it | [x/](x): Ayu programs that read what the compiler writes out, such as an OpenAPI document from `ayu endpoints` |
| How fast it is | [bench/](bench): `cargo run --release -p ayu-bench` compares each program with the same algorithm in Rust |
| The compiler's stages | README.md, "How it works": lexer, parser, typeck, codegen |
| The commands | `cargo run --` prints the usage |

## Working on it

```sh
cargo fmt --check
cargo clippy --all-targets --locked
cargo test --locked
```

CI runs these three, with warnings as errors.

- A change to the language updates `SPEC.md` (and the README's table, if it shows there) in
  the same change. They are the documentation: the site under [site/](site) is generated
  from them, and nothing in it is written by hand.
- The site's tour is the programs in [tour/](tour). CI runs them, so a change to the
  language that breaks a lesson updates the lesson, and a new feature worth teaching gets one
  (see [site/README.md](site/README.md)).
- Write in English.
- The verifier's tests are programs in `tests/verify/`, each with what `ayu check --verify`
  reports for it in a `.goals` file. A change to what is proved updates them:
  `AYU_BLESS=1 cargo test --test verify` writes them, and their diff is part of the review. Where Z3's
  version decides which counterexample it finds, the line ends `e.g. when ...` instead.
- A change to `src/lexer.rs` or `src/parser.rs` changes `selfhost/lexer` or
  `selfhost/parser` the same way: `tests/selfhost.rs` compares them over every Ayu file in
  the repository. A change to `src/ast.rs` also changes `selfhost/parser/ast.ayu` and the
  tree printers on both sides (`dump.ayu`, and `rust_tree` in the test); one to
  `src/derive.rs` changes `selfhost/parser/derive.ayu`, one to `add_prelude` in
  `src/lib.rs` changes `selfhost/typeck/prelude.ayu`, and one to `declare` (or what it
  calls: `add_sig`, `link_impls`, `resolve_type`) in `src/typeck.rs` changes
  `selfhost/typeck/declare.ayu`, and `declarations` if what it collects changes; one to
  `src/package.rs` changes `selfhost/typeck/package.ayu`.
- Methods of built-in types are listed in one place, `src/typeck/methods.rs`: the table of
  those the compiler implements, and the rule that finds the prelude's (`string_split` is
  `s.split(sep)`). A new one goes there or in the prelude, and the errors list it.
- In `src/codegen.rs`, a helper function written instruction by instruction names its locals
  with `Locals` (`let ([text, from], mut l) = Locals::params(); let len = l.i32();`), never
  by number, so adding a parameter or a local cannot shift the others.
