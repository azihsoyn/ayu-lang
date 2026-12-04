# The Ayu site

The documentation site, built with [mdBook](https://rust-lang.github.io/mdBook/).

**No page is written by hand.** The program in `gen/` makes the book's sources from the repository each
time, so the site follows the language as `SPEC.md`, `README.md` and the examples change:

| Pages | Made from |
| --- | --- |
| Introduction, the language at a glance, how the compiler works | `README.md` |
| Specification, one page per section | `SPEC.md`, cut at its `##` and `###` headings; `§7.3` becomes a link |
| Examples, one page per program | `examples/` |
| Command line | the usage text in `src/main.rs` |
| Standard packages (`std/html`) | the `pub` items of `src/std/*.ayu`, with their comments |
| The prelude | `src/prelude.ayu` |

## Viewing it

```sh
brew install mdbook      # or: cargo install mdbook
site/build.sh serve      # http://localhost:3000
```

`site/build.sh` alone writes the site to `site/book`. Both need only Cargo and mdBook.
`serve` rebuilds when a file under `site/` changes; after editing `SPEC.md` or an example,
run `cargo run -p ayu-site-gen` again.

## Publishing

`.github/workflows/site.yml` builds the site for every pull request, and publishes it to
GitHub Pages on every push to `main`. So merging a change to `SPEC.md`, the README, an
example or the compiler's keywords updates the site; nobody edits it.

It needs one setting, once: in the repository's settings, Pages, set the source to
"GitHub Actions".

## Files

| File | What it is |
| --- | --- |
| `gen/` | A Rust program (`ayu-site-gen`, no dependencies) that writes `src/` (not committed) from the repository. |
| `book.toml` | mdBook's configuration. |
| `theme/ayu-highlight.js` | Highlighting for Ayu code blocks. mdBook's highlight.js does not know Ayu. Its keywords come from `gen/`. |
| `theme/ayu.css` | The logo follows the light or dark theme; wide tables scroll. |

The highlighted keywords are generated too: `gen/` reads them from `src/lexer.rs` and
`src/parser.rs` into `theme/ayu-keywords.js` (not committed).
