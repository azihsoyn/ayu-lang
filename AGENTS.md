# For agents working on Ayu

Ayu is a programming language that compiles to WebAssembly. The compiler is written in Rust.

## Where things are

| To learn | Read |
| --- | --- |
| The language, its design and what is implemented | [SPEC.md](SPEC.md): one file, to search as a whole (`ayu mcp`'s `docs` tool); read the sections you need |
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

- Before adding or changing a feature, check it against SPEC §1's two aims (know what a
  program will do before it runs; speed in the class of Go and Rust), §2's principles and
  §16's "Decided against". Say in the pull request which aim it serves.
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
- The repository's Ayu code is linted by `cargo test --test lint`: the standard packages
  (`ayu lint std/yaml`, SPEC §12.3; a file of `src/std` cannot be linted on its own),
  `examples/`, `tour/`, `selfhost/` and `x/`. Its findings must be those
  [tests/lint_kept.txt](tests/lint_kept.txt) keeps, without line and column: a new one
  fails, and so does a fixed one still listed. Fix a new finding, or keep it with
  `AYU_BLESS=1 cargo test --test lint`, which writes the file; its diff is part of the
  review, and a fix drops its line the same way.
- A change to `src/lexer.rs` or `src/parser.rs` changes `selfhost/lexer` or
  `selfhost/parser` the same way: `tests/selfhost.rs` compares them over every Ayu file in
  the repository. A change to `src/ast.rs` also changes `selfhost/parser/ast.ayu` and the
  tree printers on both sides (`dump.ayu`, and `rust_tree` in the test); one to
  `src/derive.rs` changes `selfhost/parser/derive.ayu`, one to `src/derived.rs` changes
  `selfhost/typeck/derived.ayu`, one to `add_prelude` in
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

## Status claims

Everything with a test stays true; prose about what is built drifts. So **a status claim
must be checkable or marked**: either a test holds it, or the text says *(later)* or
*(planned)* where the thing is not built. `cargo test --test docs` (`tests/docs.rs`)
checks the documents:

- **Every code block has a language**, and an Ayu block says how it is checked:

  | Info string | For | Checked |
  | --- | --- | --- |
  | ` ```ayu ` | a whole program (imports, items) | it type-checks |
  | ` ```ayu run ` followed by ` ```output ` | a program with `pub fn main` | it runs and prints exactly that |
  | ` ```ayu error <text> ` | a program the compiler must refuse | it fails, with `<text>` in the error |
  | ` ```ayu fragment ` | an excerpt: a signature, lines out of context, `...` | it lexes |
  | ` ```ayu later ` | a planned feature | nothing |

  Prefer a whole program to a fragment: a fragment is not type-checked, so it can drift.
  Other blocks name their language (`sh`, `console`, `toml`, `json`, `text`, ...). The
  site renders every `ayu ...` tag as Ayu (`site/gen/src/markdown.rs`).
- **The commands.** Each command and flag of the usage text in `src/main.rs` has a row in
  the table of SPEC §12, and a row that `ayu` does not have says *(later)*. The tools of
  `ayu mcp` are those of SPEC §12.10, with the same arguments, and the usage text names
  them all.
- **Cross-references.** Every `§N` and `§N.M` in SPEC.md, README.md and this file names a
  section that exists.
- **The registry**, [features.toml](features.toml): a feature's status, its SPEC section,
  and the words README.md's "Current limitations" use for it. An implemented feature may
  not be in the limitations or under a *(later)* heading; a decided-against one must be
  in SPEC §16's "Decided against". It lists the features whose status was once written
  wrong, not all of them: when a feature ships, update its entry, the section's
  *(later)*, the limitations and SPEC §14 together.
