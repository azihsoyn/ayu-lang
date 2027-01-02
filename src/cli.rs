//! The command line's own description: what `ayu --help` prints, and what
//! `ayu docs` makes `docs/cli.md` from (SPEC §12). Each command's lines say
//! what it does; change them here when a command changes.

/// `ayu --help`: each command, its flags, and what they do.
pub const USAGE: &str = "\
usage:
  ayu build <program> [-o <out.wasm>] [--no-trace] [--verify]
                                                (--verify: leave out the contract checks
                                                 that `ayu check --verify` proves)
  ayu build <program> --selfhost [-o <out.wasm>] [--no-trace] [--verify] [--exe ... | --target web ...]
                                                (built by the compiler written in Ayu, selfhost/,
                                                 in place of this one, to compare the two; the
                                                 first build builds that compiler; with --exe or
                                                 --target web, an executable or a page as below;
                                                 --verify: what this compiler's verifier proves
                                                 of the program's own functions is left out)
  ayu build <program> --target web [-o <dir>] [--debug] [--vdom]  (a page: <dir>/index.html, ayu.js, the module, and each compressed as .br and .gz; --debug keeps the functions' names and compresses nothing; --vdom draws each message's page with view and compares it with the last, in place of the updates compiled from update and view)
                                                (what the project says of its pages is in its
                                                 ayu.toml, for `ayu dev` too:
                                                   [web]
                                                   title = \"Rods\"       (the page's title)
                                                   lang = \"ja\"          (<html lang>; \"en\")
                                                   style = \"style.css\"  (the style sheet, in
                                                                         place of Ayu's own)
                                                   files = \"public\"     (a directory whose files
                                                                         go beside index.html)
                                                 and what its <head> has besides is the program's
                                                 `fn head() -> html.Head = <head>...</head>`)
  ayu build <program> --exe [-o <file>] [--runner <ayu-runner or ayu binary>] [--debug | --release]
                                                (one executable that runs `main`, compiled ahead
                                                 of time for the runner's platform; the runner
                                                 is the ayu-runner next to this ayu, else this ayu;
                                                 it runs in release mode unless --debug, and
                                                 AYU_MODE=debug or release overrides either)
  ayu run <program> [function] [int args...] [--trace[=file]] [--profile[=file]] [--perf-map] [--verify]
                                                (function defaults to `main`)
          [--sample[=file]]                     (the lines the time goes to, by samples of the
                                                 run; the stacks go to a file, sample.folded)
          [--counts]                            (the objects and bytes each line allocates, and
                                                 the references it adds)
          [--debug | --release]                 (debug by default: a failed assert_eq and a log
                                                 line show a Detailed value's detailed text;
                                                 what the program computes is the same)
          [--record[=file.ayurec]]              (record the run, to replay it exactly)
          [--selfhost]                          (built by the compiler written in Ayu, as
                                                 `ayu build --selfhost` builds it, or for
                                                 --record; not with --sample or --counts)
          [-- program args...]                  (what `args()` returns)
  ayu replay <file.ayurec> [--trace[=file]] [--profile[=file]]
                                                (replay a recorded run, without the network)
  ayu dev [<server>] [--page <page>] [--port N] [--to <host:port>] [--selfhost]
                                                (run the server again on each save that checks;
                                                 with a page, serve it on 127.0.0.1:N (3000),
                                                 pass the rest on to the server (127.0.0.1:8080),
                                                 and reload the page after each rebuild;
                                                 --selfhost: both built by the compiler written
                                                 in Ayu, as `ayu build --selfhost` builds them)
  ayu replay <file.ayurec> --list [--json]     (the recorded calls a counterfactual replay
                                                 can change, and their selectors)
  ayu replay <file.ayurec> [--override <selector>=<value>]... [--inject <selector>=<fault>]...
          [--json] [--record=<out.ayurec>]      (replay it with those answers changed, next to
                                                 a faithful replay; a selector is
                                                 [<task>/]<call>[#<n>|#*], e.g. db.query#2;
                                                 a fault is timeout, cancelled, error:<msg>,
                                                 unique[:<constraint>], ...; it stops at the
                                                 first call the recording has no answer for)
  ayu replay <file.ayurec>... --against <program> [--override ...] [--inject ...] [--json]
          [--selfhost]                          (replay each recorded run on another version
                                                 of the program, with the recorded answers
                                                 only, next to a faithful replay; exit 1 if
                                                 one ends otherwise than recorded; --selfhost:
                                                 that version built by the compiler written
                                                 in Ayu)
  ayu why <file.ayurec> <file.ayu>:<line> <variable> [--nth N] [--depth D] [--json]
          [--program <program>]                 (why the variable bound on that line had its
                                                 value in the recorded run: the bindings,
                                                 calls and conditions it came from, as a
                                                 tree; the last binding unless --nth)
  ayu why <file.ayurec> <program> --output N [--depth D] [--json]
                                                (the same, for the N-th line it printed)
  ayu test [path[:line]...] [--name S] [--affected [REV]] [-j N] [--json] [--seed N]
          [--explore N] [--systematic [--preemptions K]] [--schedule S] [--max-work N]
          [--debug | --release] [--mutate [--in-diff [REV]]] [--trace[=file]]
                                                (run the `test` blocks of the programs
                                                 and packages under the paths, the
                                                 project with none; file:line, the test
                                                 written there; N at once (the
                                                 cores, at most 8); --name keeps the
                                                 tests whose name has S; --affected
                                                 those whose code differs from REV's,
                                                 where the branch left origin/main
                                                 by default; --mutate writes each
                                                 operator of their code another way and
                                                 says which no test notices (--in-diff:
                                                 on the lines changed since REV);
                                                 --systematic runs every thread schedule
                                                 with at most K preemptions, 2 by default;
                                                 a thread that runs more than N
                                                 instructions fails, 50,000,000,000 by
                                                 default; --trace writes what each test's
                                                 first run and failing run did, for
                                                 Perfetto, to trace.json by default)
          [--selfhost]                          (the tests built by the compiler written in
                                                 Ayu; every test runs, none kept as passed;
                                                 not with --mutate)
  ayu bench <program> [--json] [--time MS] [--samples N] [filter]
          [--save DIR | --compare DIR]          (measure the program's `bench` blocks: the
                                                 time, objects and bytes of one run of each
                                                 `measure`, the median of N samples (5)
                                                 that take MS together (1000); --save keeps
                                                 the module, and --compare measures it in
                                                 turn with the one built now)
          [--selfhost]                          (the benches built by the compiler written
                                                 in Ayu; with --compare, against a module
                                                 that either compiler built)
  ayu check <program> [--json] [--verify] [--coverage] [--db [[<name>=]<url>]]...
                                                (type-check, and report typed holes;
                                                 --verify proves contracts with Z3;
                                                 --coverage finds contracts that leave
                                                 a function's result open;
                                                 --db checks the SQL and the tables of std/db
                                                 against the database at <url>, or at
                                                 DATABASE_URL, without running it; one that
                                                 has a name is <name>=<url>, or at
                                                 <NAME>_DATABASE_URL)
  ayu check <program> --costs                   (which lines copy a whole array or make a
                                                 check that the compiler could not leave
                                                 out, and which recursions became loops)
  ayu diff <old-rev> [<new-rev>] [<program>] [--json] [--all] [--inputs [--from=<program>]...]
                                                (how each function's behavior changed since a
                                                 git revision, proved with Z3; the new version
                                                 is the working tree unless given; --inputs:
                                                 those not compared whose text changed are run
                                                 on generated inputs, old against new, and on
                                                 the arguments the tests of each --from program
                                                 call them with, or a --from recording's run
                                                 [.ayurec] replayed on the new version does,
                                                 which of its calls only, never the values)
  ayu compat [<old-rev> [<new-rev>]] [<program>] [--as vX.Y.Z] [--strict] [--json]
                                                (whether the public API still serves callers
                                                 of the old version: each change compatible,
                                                 breaking or unknown, contracts proved with Z3;
                                                 the old version is the latest vX.Y.Z tag, else
                                                 HEAD; fails if a breaking change comes without
                                                 a major bump, given by tags or --as)
  ayu certificate [<old-rev> [<new-rev>]] [<program>] [--json] [--strict] [--from=<program>]...
                  [--replay=<file.ayurec>]...
                                                (the evidence of a change, as Markdown for a
                                                 review: its API [compat], its functions'
                                                 behavior [diff --all --inputs, with the
                                                 arguments its tests, each --from program's
                                                 and its recordings' runs pass], its tests' results and work before
                                                 and after, and the recordings beside it, in
                                                 its recordings/ and each --replay replayed on
                                                 the new version [replay --against]; never a
                                                 test's output or what a recording holds; the
                                                 old version as compat takes it; --strict:
                                                 fails if any of them differs)
  ayu caps <program> [--json]                   (capabilities of every function, which way
                                                 its connections go, and the peers [net]
                                                 and the directories [fs] in ayu.toml
                                                 allow)
  ayu endpoints <program>                       (its typed endpoints and their types, as JSON)
  ayu screens <program> [--depth N] [--text S]... [-o <dir>]
                                                (the pages a web app reaches from its start,
                                                 using every handler on each page up to N
                                                 steps (3), typing each S (\"\" and \"text\")
                                                 into inputs: <dir>/index.html, a catalog,
                                                 and <dir>/screens.txt, to compare)
  ayu lint [--fix] [--json] [program]          (built-in lint rules; --fix applies their
                                                 fixes; the program defaults to `.`; a
                                                 standard package by its import path, as
                                                 `ayu lint std/yaml`)
  ayu fill <program> [--tries N]                (have a model fill in the holes until the
                                                 code compiles and its contracts are proved;
                                                 runs $AYU_FILL_CMD, e.g. `claude -p`, with
                                                 the prompt on stdin; 3 tries per hole)
  ayu fmt [--check] [path...]                   (format .ayu files in place; directories
                                                 recursively, `.` by default; --check only
                                                 lists the files that would change)
  ayu lsp                                       (a language server on stdio: diagnostics,
                                                 definitions, references, hover and symbols
                                                 for an editor or an agent)
  ayu docs [-o <dir>] [--check]                (the reference: this help as <dir>/cli.md, and
                                                 the prelude and the standard packages, made
                                                 from their `///` comments, as <dir>/prelude.md
                                                 and <dir>/std/<package>.md (docs); --check:
                                                 say which differ)
  ayu mcp                                       (a Model Context Protocol server on stdio:
                                                 check, verify, coverage, diff, compat, test,
                                                 lint, caps, why, endpoints, symbols,
                                                 package, methods, docs and fmt as tools
                                                 for AI agents)
  ayu get [host/owner/repo[@vX.Y.Z]]...         (add or update dependencies in ayu.toml,
                                                 fetch them, and write ayu.lock)
  ayu version [--changes | --experimental]      (the compiler's version and the language
                                                 versions it compiles; --changes lists the
                                                 changes gated by language version,
                                                 --experimental the experimental features)

The program a command takes is a .ayu file, or a directory: its .ayu files form one
package.";
