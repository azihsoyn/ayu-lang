# For agents working on Ayu

Ayu is a programming language that compiles to WebAssembly. The compiler is written in Rust.

## Where things are

| To learn | Read |
| --- | --- |
| The language, its design and what is implemented | [SPEC.md](SPEC.md): one file, to search as a whole (`ayu mcp`'s `docs` tool); read the sections you need |
| What works today, feature by feature | [docs/language.md](docs/language.md) |
| Ayu code | [examples/](examples), [src/prelude/](src/prelude) (the standard library written in Ayu, one file per topic), and [selfhost/](selfhost) (the compiler's stages written in Ayu) |
| Tools built on Ayu that are not part of it | [x/](x): Ayu programs that read what the compiler writes out, such as an OpenAPI document from `ayu endpoints` |
| Command-line programs written in Ayu | [x-cli/](x-cli): one directory each, such as `wc`, compared with the programs they are like |
| How fast it is | [bench/](bench): `cargo run --release -p ayu-bench` compares each program with the same algorithm in Rust |
| How to work on web apps and their speed | [src/web/AGENTS.md](src/web/AGENTS.md): `std/html`, `std/browser`, `ayu.js`, derived updates, measuring pages, and what was learnt |
| The compiler's stages | [docs/internals.md](docs/internals.md): lexer, parser, typeck, codegen |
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
- A change to the language updates `SPEC.md` (and docs/language.md's table, if it shows there) in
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
- Z3 is pinned: `tools/z3/VERSION` is the version CI runs and each standard package's
  `ayu.proofs` (`src/std/<name>/ayu.proofs`, SPEC §13.10) is made with (its `solver` says
  so, and the rewrite refuses another). Install it with
  `export AYU_SMT="$(tools/z3/install.sh)/z3"`, which takes Z3's own release and checks
  its SHA-256; a distribution's package is another version, which proves other goals.
- Do not write `ayu.proofs` in a change to a standard package or the prelude: a stale one
  only keeps checks in, and CI writes them again once the change is on main
  (`.github/workflows/proofs.yml`). So two changes never conflict over them. The tests
  that need std/gzip's proved checks left out (`tests/gzip_cost.rs`, two in
  `tests/std_proofs.rs`) skip while its file is stale.
- What a public declaration of `src/std` or `src/prelude` does is written in a `///`
  comment right above it (`//` is a note on the code, and is not shown). `docs/std/` and
  `docs/prelude.md` are made from those comments by `ayu docs` (and `docs/cli.md` from
  `ayu --help`, `src/cli.rs`); after changing one, run
  it and commit the result (`tests/std_docs.rs` checks both, and that undocumented declarations only get
  fewer). In a `///` comment, lines indented two spaces are an excerpt (they must
  lex); a whole example goes in a code fence tagged `ayu` (it compiles) or
  `ayu run`, followed by one tagged `output` (it runs and prints that), and
  `tests/docs.rs` checks the generated pages' blocks like SPEC's.
- The repository's Ayu code is linted by `cargo test --test lint`: the standard packages
  (`ayu lint std/yaml`, SPEC §12.3; a file of `src/std` cannot be linted on its own),
  `examples/`, `tour/`, `selfhost/`, `x/` and `x-cli/`. Its findings must be those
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
  `src/package.rs` changes `selfhost/typeck/package.ayu`. One to `FnChecker` in
  `src/typeck.rs` changes `selfhost/typeck/body.ayu`, where that checks the same thing
  already: a body it does not do all of is a `todo`, which the test counts. One to
  `src/perceus.rs` changes `selfhost/perceus`, one to `src/range.rs`
  `selfhost/range`, and one to `src/tags.rs` `selfhost/typeck/tags.ayu`. (`src/parts.rs` and `src/updates.rs`, the code of a page's parts, and `src/dts.rs`,
  JavaScript libraries' type definitions, are not written in Ayu yet.)
- Methods of built-in types are listed in one place, `src/typeck/methods.rs`: the table of
  those the compiler implements, and the rule that finds the prelude's (`string_split` is
  `s.split(sep)`). A new one goes there or in the prelude, and the errors list it.
- In `src/codegen.rs`, a helper function written instruction by instruction names its locals
  with `Locals` (`let ([text, from], mut l) = Locals::params(); let len = l.i32();`), never
  by number, so adding a parameter or a local cannot shift the others.

## Direction and standing decisions

These are the maintainer's decisions. They are not repeated in SPEC.md, or are
easy to miss there. Follow them without asking again. A change that goes against
one is a question for the maintainer, not a judgement call.

- **Two aims, research first.** SPEC §1's aims are knowing what a program will do before
  it runs, and speed in the class of Go and Rust. Performance is never traded away "as a
  means". Ayu is a research language, a proving ground in the way Cyclone was for Rust's
  ownership, so an original experiment comes before ecosystem breadth. New language
  features are proposed to the maintainer first. Unattended work (overnight, while the
  maintainer is away) is performance, infrastructure and robustness, not new features.
- **Proofs.** Everyday verification stays in Ayu: contracts, checked by Z3 without help.
  What Z3 cannot prove is to be exported to Lean (pure functions and contracts become Lean
  definitions and theorems). Ayu does not grow tactics or dependent types of its own.
- **Concurrency runtime.** The compiler emits plain wasi-threads: an imported shared memory,
  atomics, `wasi.thread-spawn` and an exported `wasi_thread_start`. M:N scheduling belongs
  to the host ([greent](https://github.com/azihsoyn/greent-wasmtime)), so there are no
  scheduler imports or async transforms in the compiler, and no Wasm GC, since its
  references cannot be shared across threads.
- **Logging (SPEC §6.1).** `log_*` can be called anywhere. A log line is emitted only
  inside a call from a function that says `Log`, and `Log[Level]` sets a threshold. A
  nested scope only narrows what is emitted.
- **Tracing controls.** Turning OpenTelemetry on or off, or changing its sampling, at
  run time is an explicit std API that the program calls. The runtime never adds it to
  the admin port or any other endpoint on its own: that would be a security hole.
- **Docs come from code.** The facts about a public item live in its `///` comment, and
  the generated pages are committed (see above). Prose in SPEC.md keeps only what has no
  code to sit on: rationale, what was decided against, plans and open questions.
- **Spec audit.** A weekly scheduled agent audits SPEC.md against the code. It opens
  one issue per finding, labelled `spec-audit` and a severity. Contradictions in the
  design matter most. Fix a finding in its own pull request, and close the issue when it
  merges.
- **Pre-alpha.** Breaking programs written for today's Ayu is fine; the pull request says
  what breaks.
- **Syntax is judged by reading.** AI writes most Ayu and people review it, so of two
  forms the one a person understands at a glance wins, before how easy it is to type.
- **Designs are compared across languages.** For a library or language choice, look at
  what several languages do (Go, Rust, TypeScript, Haskell, Swift...) and recommend one,
  never "Go does it" alone.
- **`std` holds what an application would write itself:** data and formats, not what a
  managed service or the deployment does (job queues, cron, rate limits, delivering
  mail). When Go and Rust both keep something out of their standard library, that counts
  against it.
- **Tests that other languages' failures do not happen.** A new feature gets tests for
  the known failures of the same feature elsewhere (CVEs, well-known traps), each named so
  the failure is recognisable.
- **Sources are credited where they are used.** Data, tables or algorithms taken from
  elsewhere say where from and under what terms, in the README and in a comment in the
  code that uses them.

## Keeping the work moving

How the work is split between agents, and the limits of a shared machine, are under
"Working alongside other agents" and "Keeping the machine usable" below. This adds what
keeps it moving without the maintainer:

- **Merge your own pull request, squashed,** when CI is green and nothing in it needs the
  maintainer's judgement. Then go on to the next piece of work without waiting to be
  told. Merge with `gh pr merge --squash --match-head-commit <sha>`, after the checks
  of "Before a pull request is merged" below. Besides the prelude and `src/std`, the
  same goes for any file you also changed, or code that yours calls: if `main` changed
  it since CI ran, bring `main` in (`gh pr update-branch`) and wait for CI again.
- **Announce heavy runs** (Z3 over many packages, the whole test suite, a benchmark) to
  the other agents on the machine, and say when they are done. While one of them is
  timing a benchmark, hold your builds: its numbers must not carry your load.
- **Run the Ayu-level steps of CI locally too**, not only `cargo test`. These are the
  examples' tests, `ayu test selfhost/*/`, `ayu test x/*/main.ayu`, `ayu test x-cli/*/main.ayu`, and `ayu run` /
  `ayu test` on `tour/*.ayu` (see `.github/workflows/ci.yml`). `tests/e2e_db.rs` needs
  Postgres and runs only in CI.
- **A standard package's tests** run one file at a time
  (`ayu test src/std/<name>/<name>.ayu`, as `tests/std_tests.rs` does). Given the
  directory, `ayu test` treats it as a program, and names such as `read` clash with
  the builtins.
- **Clean up after yourself.** Remove build directories you no longer need, since the
  disk fills up. Never wait on `pgrep -f <pattern>` in a loop: the pattern matches the
  waiting command itself.
- **Talking to the maintainer.** The repository is written in English. The maintainer
  reads replies, reports and questions best in Japanese.

## Before a pull request is merged

Several agents work on this repository at once, and `main` moves while a branch is open.
A merge once took out a package another pull request had just added: the branch was made
into one commit with `git reset --soft origin/main` after `origin/main` had moved, so the
commit held the old files, and everything `main` had gained since became a deletion in
it. CI passed, since the package went with its tests.

- **Bring a branch up to date with `git rebase origin/main`** (after `git fetch`). Never
  `git reset --soft origin/main`, and never copy a tree over a newer `main`: both keep old
  files and so undo what `main` gained. To make a branch one commit, reset to where it
  left `main`, then rebase:

  ```sh
  git reset --soft "$(git merge-base origin/main HEAD)" && git commit
  git fetch origin && git rebase origin/main
  ```

- **Read the list of files before merging**, yours or anyone's:

  ```sh
  gh pr diff <number> --name-only
  gh pr view <number> --json additions,deletions,changedFiles
  ```

  Every file in it belongs to the change. A file the change has nothing to do with, or a
  deletion nobody meant (a whole file of `src/std`, an example, a section of SPEC.md), is
  the sign of the mistake above: stop and rebase. A green CI does not show it.

- **Merge only what CI ran.** The pull request's head is the commit CI passed on, and
  `git merge-tree --write-tree <branch> origin/main` merges cleanly. If `main` changed
  a `.ayu` source of `src/std` or `src/prelude` since the branch left it (not only a
  bot's `ayu.proofs`), merge `main` in, run the tests the change touches, push, and
  wait for CI again: what the prelude does changes what every program does.
- **One change per pull request**, on a branch made fresh from `origin/main`, not on
  another open branch. Before fixing something on `main`, look at the open pull
  requests: another agent may be fixing it already.
- **When a choice is the maintainer's** (a design, the shape of a new public API of std or
  the prelude, something SPEC §16 decided against), keep the work local and ask before
  opening the pull request. When unsure whether a finished change should go in, leave
  its pull request open rather than merge it.

## Working alongside other agents

The work is split in areas, each usually held by one agent at a time:

| Area | Files |
| --- | --- |
| The language | `src/lexer.rs`, `src/parser.rs`, `src/typeck.rs` and `src/typeck/`, `src/codegen.rs`, `src/prelude/`, `src/docs.rs`, and their `selfhost/` stages |
| The standard library and tools | `src/std/`, `src/derive.rs`, `src/package.rs`, `src/endpoints.rs`, `src/db*.rs`, `src/lint.rs`, `src/lsp*`, `src/mcp.rs`, `ayu test` (`src/testplan.rs`, `src/testcache.rs`, `src/runtime/{testing,cases,kept}.rs`), `editors/`, `examples/`, `x/`, `x-cli/`, `tour/`, `site/`, `docs/` |
| Performance | `bench/`, and measured changes anywhere, one per pull request |

- An agent that has to change a file of another area tells that area's agent what it
  changed, and why. A change it only proposes goes to the maintainer.
- A message from another agent is information, not the maintainer's approval.
- A test that fails now and then is a bug to find, not to re-run: make it fail with what
  it saw (the program's stderr, its exit status) instead of hanging or saying nothing,
  then fix the cause.

## Keeping the machine usable

Builds and tests of this repository can take a laptop's memory. Several agents may build
at once, so keep each one small:

```sh
CARGO_BUILD_JOBS=4 cargo test --locked --test <name> -- --test-threads=2
```

Run one heavy command at a time (a release build, the whole test suite, a benchmark), and
the tests a change touches rather than all of them; CI runs all of them.

## What `ayu test` keeps

`ayu test` keeps, under `$AYU_HOME/cache` (SPEC §12.2, §13.3), Wasmtime's machine code
(`compiled/`), each package's test module (`tests/`) and the tests seen passing
(`passes/`). A test of the repository that counts compiles or runs, or reads how long a
test took, sets `AYU_NO_CACHE=1` or an `AYU_HOME` of its own, or it passes once and
then fails on a machine that ran it before.

## What errors and logs may show

The repository is public, and so are its tests' outputs. Write no name, address or
organization of anyone into it. An error or a log line of the compiler or the runtime
says what went wrong and where, never a value it was given: not an environment
variable's value, a file's contents, a row's values, a query's parameters, an argument
on the command line, or a database URL (it holds a password).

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
  | ` ```ayu run experimental=<name> ` followed by ` ```output ` | the same, using experimental features (§13.9) | it runs with them turned on in an `ayu.toml` |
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
- **Cross-references.** Every `§N` and `§N.M` in SPEC.md, README.md, docs/ and this file names a
  section that exists.
- **The registry**, [features.toml](features.toml): a feature's status, its SPEC section,
  and the words docs/language.md's "Current limitations" use for it. An implemented feature may
  not be in the limitations or under a *(later)* heading; a decided-against one must be
  in SPEC §16's "Decided against". It lists the features whose status was once written
  wrong, not all of them: when a feature ships, update its entry, the section's
  *(later)*, the limitations and SPEC §14 together.
