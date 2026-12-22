# The Ayu site

The documentation site, built with [mdBook](https://rust-lang.github.io/mdBook/).

**No page is written by hand** (the tour's lessons are Ayu programs, in `tour/`). The program in `gen/` makes the book's sources from the repository each
time, so the site follows the language as `SPEC.md`, `README.md` and the examples change:

| Pages | Made from |
| --- | --- |
| Introduction, and Installation from its section `Install` | `README.md` |
| The language at a glance, how the compiler works | `docs/language.md`, `docs/internals.md`; the README's sections of those names where the files are not there |
| Specification, one page per section | `SPEC.md`, cut at its `##` and `###` headings; `§7.3` becomes a link |
| Tour, one page per lesson | `tour/`: a lesson's leading comment is its text, the rest its program |
| Examples, one page per program | `examples/` |
| Command line | the usage text in `src/main.rs` |
| Standard packages (`std/html`) | the `pub` items of `src/std/*/*.ayu`, with their comments |
| The prelude | `src/prelude/*.ayu` |
| Playground, and the Run buttons on examples | `playground/` (the compiler built for WebAssembly), `src/web/ayu.js`, and the examples a page can run |
| Benchmarks | `bench/results/`, what `bench/json/run.sh --keep` measured; no page while there is nothing in it |

## Viewing it

```sh
brew install mdbook      # or: cargo install mdbook
rustup target add wasm32-unknown-unknown   # for the playground
site/build.sh serve      # http://localhost:3000
```

`site/build.sh` alone writes the site to `site/book`. Both need only Cargo and mdBook.
`serve` rebuilds when a file under `site/` changes; after editing `SPEC.md` or an example,
run `cargo run -p ayu-site-gen` again.

## The tour

A lesson is an Ayu program in `tour/`, named `NN-topic.ayu`. Its leading comment is the
lesson: the first line is the title, the rest is Markdown. What follows is the program the
page shows in an editor, beside the text.

```
// Hello, Ayu
//
// A program starts at `main`. ...

pub fn main() with Stdio {
  print("hello")
}
```

- Lessons appear in the order of their names. To add one, add a file.
- CI runs every lesson with `ayu run` and `ayu test`, and checks `ayu fmt`. After the site
  is built, `site/playground/test.mjs` runs the lessons again as the page does. So a lesson
  cannot fall behind the language unnoticed.
- A lesson that needs what a page lacks (`Fs`, `Net`) is shown as plain code.
- At the top of each lesson, the tour's navigation links the lessons before and after,
  lists them all, and marks those the reader has done: run in the page, or read when the
  program cannot run there. It is an Ayu app, [`lessons/`](lessons), told the lessons by
  `playground/lessons.json` (which the generator writes) and keeping what was done in the
  browser's storage.

## The playground

Programs on the site run in the reader's browser, with the real compiler:

- `playground/` is a crate that wraps the compiler (`ayu::check`, `codegen`) and builds for
  `wasm32-unknown-unknown`, about 1 MB. It depends on the compiler without its `runner`
  feature, that is, without Wasmtime.
- The module it makes is the one `ayu build --target web` makes, and the same runtime,
  `src/web/ayu.js`, runs it.
- A program with threads is built as `ayu test` builds it, and `playground/threads.js` runs
  its threads one at a time under the same deterministic scheduler as `src/sched.rs`: a
  schedule seed gives the same run in the page and with `ayu test --seed`. A thread that
  is not running is a paused WebAssembly call, which needs JavaScript Promise Integration
  (Chrome and Edge have it; elsewhere the page says that it cannot run the program).
- Both happen in a worker (`playground/worker.js`), which the page ends if a program runs
  for more than 5 seconds.
- A web app (`std/browser`) stays running in the worker. The worker sends the page it
  describes, `theme/playground.js` draws it under the editor (with `draw` of `ayu.js`,
  after taking out what could run code of its own), and sends the page's events back.
- The playground page's editor starts with the program its address links to (`#code=`,
  the program's UTF-8 in URL base64), or a first program, and the address follows the
  program as it changes. A link pasted into the address bar later loads its program too. That, the copy button and loading the examples is an Ayu app,
  [`play/`](play).
- `theme/playground.js` turns a code block marked `ayu,run`, and the playground page, into
  an editor with a Run button, and a Test button when the program has `test` blocks. The generator marks the examples whose capabilities a page
  has (`Stdio`, `Random`, `Clock`, `Spawn`).
- The bar under each editor (Run, Test, Reset, the examples, what the last run did) is an
  Ayu app, [`controls/`](controls), made with `browser.page_app(...).js(...)` (SPEC §10.4).
  - It decides what the bar offers and says. What it asks the page to do is a `ToPage`
    (`Run`, `Reset`, `Example`), and what `theme/playground.js` tells it is a `FromPage`
    (`Edited`, `Done`, ...): two enums of its own, sent as JSON.
  - `site/build.sh` builds it with `ayu build --target web`, and the tour's navigation
    (`lessons/`) the same way.
  - CI runs its tests and lints it.
  - The editor, the worker and the output stay in JavaScript.

`node site/playground/test.mjs` checks, after a build, that every example offered runs,
that errors, failed contracts, holes and deadlocks are reported, and that the bar asks for
and shows what it should. It needs Node 25 or later
(for JavaScript Promise Integration).

## The benchmarks pages

An Ayu app, [`bench/`](bench), draws the measurements in `bench/results/`, which the
generator copies to `bench-results/`: bars for each benchmark, two entrants against each
other, and a table (in MB/s, or in ms as `bench/README.md` has them). `theme/playground.js` fetches `index.json` and the file the app asks for.

- Each `kind` in `index.json` has a page (`benchmarks/json`), and `benchmarks/` lists them.
  A new kind gets its page by itself; its title and what it measures are in `BENCHMARKS`
  (`gen/src/main.rs`).
- The numbers, the conditions and the notes all come from the measurement's file. To
  publish new ones, measure again with `bench/json/run.sh --keep`.
- Where an entrant has a `note` (it does something else than the others), its name has a
  `*`, and the note stands below.
- Less than 3% apart is called level.

## The landing page

The site's root, `index.html`, is the landing page, written in Ayu:
`landing/main.ayu` draws it in markup (SPEC §10.4) and writes it once as static HTML with
`html.render`, with no Wasm and no script. `site/build.sh` writes it over the book's
`index.html` once mdBook is done, with `landing/style.css` and the logos under
`book/landing/`; the book's first page is `introduction.html`, and every other page keeps
its path. `site/build.sh serve` serves the book alone. `site/landing/build.sh` by itself
writes the page to `site/landing/out` (not committed). Its numbers link to where they come
from, and `ayu check --verify site/landing/main.ayu` proves that each bar stays between 0
and 100%.

A link to the landing page or to an article shows a card: their `og:` and `twitter:` tags
name `landing/card.png`, a 1200 by 630 picture. It is a screenshot of `landing/card.html`
at that size, taken in a browser (a `file:` page may be refused: serve the repository, for
example with `python3 -m http.server`, and open `site/landing/card.html` there). After
changing the page, take the screenshot again and commit both.

Last, `ayu-site-gen pages book` finishes the built site. Every page gets its address
(`rel="canonical"`); a page of the book also gets a description of its own, its first
paragraph, in place of the book's, and the card tags the landing page has; mdBook's
`print.html` and `toc.html`, which repeat the others, are kept out of search (`noindex`). The
landing page also gets schema.org data (JSON-LD): Ayu's source code, its site, its
repository and its licenses.
It also takes the `.html` off the links between pages (`gen/src/links.rs`), in the pages and
in mdBook's sidebar and search: GitHub Pages serves `tour/01-hello.html` at `tour/01-hello`
too. So the built site needs a server that does the same; `site/build.sh serve` comes before
this step and keeps the files' names. An article's `id` in the feed keeps its `.html`, or
readers would show it as new.

It then writes `sitemap.xml`, every page but those two and `404.html`, and a `robots.txt`
that names it.

## Articles

An article is a Markdown file in `blog/`, and its file name is its address:
`blog/<slug>.md` is served at `/blog/<slug>`, and at `/blog/<slug>.html`, the address it had
first. HN and X link to them, so a slug never
changes once an article is out. The Markdown is the source, as `tour/`'s programs are; the
page is generated. `site/build.sh` runs `ayu-site-gen blog book/blog` after the landing
page: it renders each article with pulldown-cmark into a page of its own, outside the book's
sidebar, with the landing page's stylesheet and `blog/style.css` and no script, and lists
them in `book/blog/index.html`. An article's first heading is its title and its first
paragraph its description. Its code blocks follow the same rules as SPEC's, and
`tests/docs.rs` checks them.

An article starts with the day it came out, and the build stops without one:

```text
---
date: 2026-12-17
---
```

The page shows the date above the title and gives it to search engines
(`article:published_time` and schema.org's `BlogPosting`). The list puts the newest
article first, and `book/blog/feed.xml` is an Atom feed of them; its `updated` is the
newest article's day, so building the site again does not change it.

An article can have a card of its own, `blog/<slug>.png`, which a link to it shows
instead of the landing page's. Make it from `blog/card.html`, which is not served: serve
the repository on localhost, open
`site/blog/card.html?title=<title>&line=<one line>&date=<17 December 2026>` at 1200 by
630, and save a screenshot as `blog/<slug>.png`.

## Publishing

`.github/workflows/site.yml` builds the site for every pull request, and publishes it to
GitHub Pages on every push to `main`. So merging a change to `SPEC.md`, the README, an
example or the compiler's keywords updates the site; nobody edits it.

It needs one setting, once: in the repository's settings, Pages, set the source to
"GitHub Actions".

## Files

| File | What it is |
| --- | --- |
| `gen/` | A Rust program (`ayu-site-gen`) that writes `src/` (not committed) from the repository, and the articles' pages. Its one dependency, pulldown-cmark, renders the articles. |
| `book.toml` | mdBook's configuration. |
| `theme/ayu-highlight.js` | Highlighting for Ayu code blocks. mdBook's highlight.js does not know Ayu. Its keywords come from `gen/`. |
| `playground/` | The compiler as a WebAssembly module (`ayu-playground`), its loader and the worker. |
| `controls/` | The bar under each editor, an Ayu app. |
| `bench/` | The benchmarks pages, an Ayu app. |
| `landing/` | The landing page, an Ayu program that writes it, its stylesheet, and the picture a link to the site shows (`card.png`, made from `card.html`). |
| `blog/` | The articles, one Markdown file each, and their stylesheet. |
| `theme/playground.js`, `theme/playground.css` | The editor, and what the bar asks for. |
| `theme/ayu.css` | The logo follows the light or dark theme; wide tables scroll. |

The highlighted keywords are generated too: `gen/` reads them from `src/lexer.rs` and
`src/parser.rs` into `theme/ayu-keywords.js` (not committed).
