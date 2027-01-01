# For agents working on Ayu's frontend

This page is for an agent that owns web apps in Ayu: `std/html`, `std/browser`, the runtime `ayu.js`, and
derived updates (SPEC §10.4, "Compiled updates"). It covers what the work
aims at, what was decided, how to measure, and what was learnt. Read it together with the
repository's [AGENTS.md](../../AGENTS.md); it adds to that page and changes none of it. How
the benchmarks run is in [bench/frontend/README.md](../../bench/frontend/README.md).

## The files

| What | Where |
| --- | --- |
| Apps: `init`, `update`, `view`, commands, subscriptions | `src/std/browser/browser.ayu` |
| The page's runtime, and its minified forms | `src/web/ayu.js`; `ayu.min.js`, `ayu.nojobs.min.js` and `ayu.lean.min.js` are written by `cargo run -p ayu-minify-runtime` after every change to it |
| What `ayu build --target web` writes | `src/web.rs` |
| Derived updates: what each message changes, and the code that follows it | `src/updates.rs`, `tests/derived_updates.rs` |
| Benchmarks against vanilla JS, React, Solid and Svelte | `bench/frontend/` |

## The aim

A frontend framework for the AI era, not a copy of React. Aim at the best result, and
change the compiler, the runtime or the language where they stand in the way: compiler
complexity is fine, since agents maintain it. Speed is measured against hand-written
vanilla JS and against React, Solid and Svelte.

- **Nothing is written by the user for speed.** No memo, no signals. People write plain
  values, operations and `view`; the compiler writes each part's own code to change the
  page from one value to the next (no generic diffing runtime).
- **Costs are visible.** The build reports, for each `let` of a page, whether it is followed by its changes
  or worked out again, and why (`updates.json`, and the `updates:` lines). A
  fallback that a refactor makes silently O(n) is the failure to prevent.
- **Three tiers.** Loops and Array methods are recognised as they are written; standard
  operators (`filter`, `sum_by`, `sort_by(c).take(k)`, `window(from, n)`) have their own
  rules for changes; a structure of its own only when a concrete case needs one.
- **How, never when.** An optimization may change how work is done, not when it runs.
  Sorting while the page is idle was rejected: the code did not say so. A gain that only
  moves work out of what is timed is no gain; say so and measure the worst case.

## Decided

- `xs.window(from, n)` for pages of a list (not `drop.take`, not `page`); a page's cost
  follows the rows it shows. Scroll events for virtual scrolling come later.
- An app is a part, the outermost: `browser.page_app(first, view, opened)`. What an
  operation asks for is a call `with Dom`; what a page listens to is placed in it. (The Elm
  style, with messages, `Cmd` and `Sub`, was taken out: SPEC §16.)
- A further feature of the whole app is a method on it (`.js(op)`, `.keep_on_reload()`),
  never another parameter.
- Server push is SSE (`http.events`), not WebSocket. `ayu dev` also works with a server
  only.
- The compiler does not decide which code runs on the server and which in the page: that
  stays written by people (the server may be in another language). A check that code is in
  the wrong place is welcome.
- Fetching JSON at parity with React, Solid and Svelte is enough; the page reads JSON in
  Wasm, they use the browser's `JSON.parse`. Faster JSON is the performance work's.
- Next, in order (2026-12-15): bundle size a bit more; routing (URL and state), whose API
  shape is confirmed with the maintainer first; then `updates` out of experimental.

## Measuring

- **Against the compiler before the change**, not only with `updates` on and off: that
  shows what derived updates do, not what the change does. Build the same page with
  both compilers (the change's file swapped back) and time them in turn.
- **Where the page runs.** `ayu bench` runs on Wasmtime; a page runs on V8. A sort that
  was as fast as before on Wasmtime made a fetch 20% slower in node, because V8 stopped
  inlining the comparison into a larger loop (keeping hot loops in small functions fixed
  it). Time a page in node, then in Chrome, before claiming a gain.
- **Chrome** runs only where a sandbox allows it: otherwise give the maintainer the
  commands (`bench/frontend/README.md`) and read the tables they paste back. Scripts pass
  `--disable-extensions`.
- **Counters.** A `--debug` build keeps the functions' names and counts what each event
  did (`mount.__ayuCosts`: operations on the page, and elements copied). A copy where none was
  expected usually means an old value was still alive when it was set.
- **10,000 rows is the real case; 100,000 is a scale check.** A real app with that many
  rows asks the server for one page.

## Size

Pages are larger than Solid's and Svelte's (2026-12-15, gzip): the pages bench is 55 KB
(module 47, `ayu.js` 8); React 69, Svelte 17, Solid 6.6. A counter is 17.6 KB. There is no
single big lever: the size is the runtime's code (std/json and std/html are about a
quarter of the module each).

- `ayu build --target web` leaves out the name section; `--debug` keeps it.
- It also writes `<file>.br` and `<file>.gz` (`web::compress`), which std/http's `files`
  sends. On made-up apps of 1, 20 and 40 screens (a list, a search, a sum and a form
  each; 2027-01-01) the module was 280, 1374 and 2508 KB, in gzip 71, 171 and 266, and in
  brotli 56, 88 and 108: what repeats from screen to screen is found by brotli, whose
  window holds the whole module. A file for each screen was estimated to take the first load
  of the 20 from 107 to 73 KB (a debug build, in brotli), which was not worth a word in
  the language yet.
- `ayu.js` comes in three sizes: whole (12.9 KB with brotli) for a page that starts a job with
  `browser.run`; without what runs jobs (10.8 KB; lines between `// ayu:jobs {` and
  `// ayu:jobs }`, `web::without_jobs`) for one that starts none; and lean (8.0 KB; lines
  between `// ayu:full {` and `// ayu:full }` left out too, `web::lean`) for a derived page
  that gives no commands and listens to nothing. It still ships
  parts a page does not import (the program runner, test and trace hooks).
- `wasm-opt -Oz` took the pages module from 42.9 to 39.0 KB on 2026-12-18 (38.1 without its
  inlining); it is not part of the build. Leaving one of its passes out at a time showed what
  counts: coalescing locals (`src/coalesce.rs` has that), then merging functions that are the
  same, then short instruction sequences. `src/coalesce.rs` now leaves out dead writes and
  code that cannot run, and shortens sequences: 42.9 to 41.5 KB, with no change in speed.
- An arm of a `match` on a standard package's variant that the program never builds is
  left out with what only it called (`src/dead_arms.rs`): a page that does not listen to
  its address has no `std/url` parser. 2026-12-17, gzip: the pages module 49.2 KB to
  45.7, a counter 7.5 to 7.3.
- Where the bytes went then (pages module, 196 KB of code before gzip): the derived view
  and update 30 KB, drop functions 20 KB (109 of them), std/json 44 KB (`Order.read_json`
  alone 9 KB, its fast path for fields in order), std/html 42 KB.
- A page's functions that are the same are one (`same_functions_merged` in `src/prune.rs`),
  unless it is built with `--debug`, whose stack traces need each name. On 2026-12-18, once
  locals were coalesced, 302 of the pages module's 723 functions were the same as another;
  merging them took it from 42.6 to 41.3 KB after gzip, and a counter from 7.0 to 6.6.
- A page's code is also shortened by what is known before it runs (`page_code_shortened` in
  `src/coalesce.rs`): the pages module 41.3 to 40.9 KB. It is for pages only: on every module
  it made `json_write` about 1% slower in Wasmtime, at the edge of what can be measured.

## Lessons from changes that were made

- **The old environment stays alive while the page is patched** (`fix(e, e1, ...)`), so
  setting an array the old one shares copies it. Kept structures (runs of 64 or 128
  elements) avoid whole copies.
- **Calls the compiler inserts into the syntax tree use the package's full path**
  (`std/browser.s_window`, not `browser.s_window`).
- **Tests read the report's wording** (`tests/derived_updates.rs`): change the text and
  the test together.
- **A changed sort or window changes when work happens.** Check the first click after a
  fetch, not only the fetch.

## Notes

The maintainer keeps a local notes file of what was found while building pages (gaps,
oddities, measured results). It is not in the repository; write findings in the pull
request, or in SPEC.md as *(later)* where they are a plan.
