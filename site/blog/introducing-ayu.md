---
date: 2026-12-16
---
# A language that proves its own code, and gets faster for it

*Ayu, a verified language for WebAssembly, built by AI agents.*

**A check the compiler can prove is a check the program does not have to
run.** Ayu proves its checks with Z3 and leaves the proved ones out of the
compiled WebAssembly: always for its standard library, and for your code with
`--verify`. In its standard library, inflating gzip data takes about
11 times fewer instructions that way: 2.7 billion with every check, 0.25
billion without the proved ones. What it cannot prove stays as a run-time
check, so, as long as the verifier is right, proving more never makes a
program less safe. It only makes it faster.

And it is built by AI agents. The first commit was on 3 December 2026; by 15
December, twelve days later, 931 pull requests had been merged.

It is pre-alpha, and its syntax will change. But you can try it in the browser
now: [the tour](https://ayu-lang.org/tour/01-hello.html), and
[the code on GitHub](https://github.com/azihsoyn/ayu-lang).

## Why: code nobody read line by line

More and more code is written by AI agents, and people review it instead of
writing it. A review is easier when the program says more about itself than its
text does: what it may touch, where it can fail, what a change changed. That is
Ayu's first aim: to tell you what a program will do before it runs, so that
people can trust code they did not read line by line. Ayu is its own test case:
agents wrote it, through pull requests that I decided on.

And it is meant for the code most of that will be: business applications. Its
standard library has an HTTP server and client, JSON, Postgres (the one
database so far, with
`ayu check --db` checking each statement against the database without running
it), settings read from the environment into a typed struct, and JSON Web
Tokens. What such an application must not get wrong is in the types: a `Secret`
cannot be printed, logged or written as JSON, personal data prints as `***` in a log
line, a type can be made linear, used exactly once, so that a transaction
left neither committed nor rolled back is a compile error, and a function
that may reach across tenants can be made to say so in its signature. Proof
tools usually live apart from code like this; Ayu puts them in it.

## Know before running

The name is the first design decision. *Ayu* (鮎) is the sweetfish, and its
kanji combines 魚, fish, and 占, divination. The language's first aim is to
tell you what a program will do before it runs.

Here is a function with a contract:

```ayu
fn discount(total: Int, percent: Int) -> Int
  requires 0 <= total && 0 <= percent && percent <= 100
  ensures result >= 0 && result <= total
  = total - total * percent / 100
```

`ayu check --verify` asks Z3 whether the `ensures` holds for every input the
`requires` allows, and whether any operation can trap. The `ensures` holds, but
one operation can trap (run on 16 December 2026 with Z3 5.4.1, the version Ayu
pins; another version may find another counterexample):

```console
$ ayu check --verify shop.ayu
shop.ayu:3:3: proved: ensures result >= 0 && result <= total (discount)
shop.ayu:4:19: might trap: `*` overflows (discount), e.g. when total = 232229573001455395, percent = 47
proved: 2 operation(s) do not overflow
error: 1 contract goal(s) might not hold
```

`Int` is 64 bits, and `total * percent` overflows long before `total` itself
does. The verifier does not stop at "might fail": it gives the input. Add an
upper bound to `total` (`total <= 1000000000000`) and the goal is proved.

Each goal ends one of three ways:

- **Proved.** The check is left out of the compiled Wasm.
- **Refuted.** You get a counterexample, as above.
- **Not checked.** The solver could not decide it in time, or it involves
  something the verifier does not reason about yet. The check stays, at run
  time, and Ayu says so; it does not claim it.

## Proofs make it faster

Bounds checks, overflow checks and contracts all cost instructions. Most
languages either always pay (checked by default) or never check (and hope).
Ayu proves what it can and pays only for the rest.

For your own code, `ayu build --verify` (or `ayu run --verify`) proves the
program and leaves out its proved checks. The standard library shows the effect
without that, because it ships its proofs: each package has an `ayu.proofs`
file, written by CI with a pinned Z3 (5.4.1), so every program gets std's
proved checks left out without running the solver itself.

Two measurements from the repository:

- **gzip.** Inflating a thousand small entries takes about 2.7 billion
  instructions with every check, and about 0.25 billion with the proved ones
  left out. The loop invariants of the decoder's tables read whole arrays on
  each pass, so checking them at run time is expensive, and proving them once
  removes that cost. (`tests/gzip_cost.rs`)
- **JSON.** Reading `canada.json` into a JSON value takes 92.7 ms with every
  check kept, and 61.8 ms with std's proved checks left out, which is how
  `ayu run` and `ayu build` build it (median of 9 runs on an arm64 laptop under a load of
  about 5 to 7, PR #943).

Ayu's other aim is speed: the speed of native code, from WebAssembly. It is
measured against Rust versions of the same programs in `bench/`, and it is not
there yet. The Rust side is native code; Ayu runs as Wasm, compiled by
Wasmtime's Cranelift. As of 2026-12-20, one of 14 programs is faster than Rust
(arrays, about 1.2x), the other 13 are between 1.1x and 2.0x slower, and the
next milestone is within about 1.5x for all of them.

*Corrected on 2026-12-20: this paragraph said that allocation-heavy trees were
2.8x faster than Rust. The Rust program was not a fair one. Against a fair one,
Ayu is about 1.2x slower.*

## Built by AI agents, with the failures in the open

AI agents write Ayu, in parallel, through pull requests, CI and review. I set
the direction and decide what gets in.

Several Claude Code sessions work on Ayu at the same time: one on the language
and the verifier, one on the standard library and tooling, one on performance,
and now one on this kind of writing. They coordinate through pull requests and
messages, and a repository file (`AGENTS.md`) holds the standing decisions:
for example, a change to the language updates `SPEC.md` in the same pull
request, and a status claim must be checked by a test or marked *(later)*.

Agents make mistakes that look like the mistakes of people. Two from the same
day:

- **The verifier was wrong under load (#932).** On a busy CI machine, the
  solver timed out while looking for loop invariants, and the invariants were
  dropped silently. Goals that hold were then reported with counterexamples
  that cannot happen (one with `s = ""`, where the loop never runs). The fix:
  a refutation made without its invariants is reported as not checked.
- **Proved, but never used (#945).** The verifier proved array indexes in
  bounds, but the step that removes proved checks had no case for them, so
  every one stayed in the code. Nothing was unsafe; it was just slower than it
  had earned.

Both were the safe kind of failure: a false refutation keeps a check, and so
does a proof that is not used.
The opposite, a wrong proof, would remove a check that was needed. That is the
risk this design takes.

And one about process: a branch was once squashed with `git reset --soft
origin/main` after `main` had moved, and the merge quietly deleted a package
another pull request had just added. CI passed, because the package left with
its tests. `AGENTS.md` now says how to rebase instead, and to read a pull
request's file list before merging.

## How it differs from Dafny, SPARK and Liquid Haskell

These are where the ideas come from, and each of them proves more than Ayu
does today.

- **Dafny** verifies a program as part of every build (unless `--no-verify`
  turns it off), and compiles to C#, Java, JavaScript, Go and Python, with C++
  in part.
- **SPARK** is the closest in spirit: once GNATprove has proved code free of
  run-time errors, its programmer may compile it with the checks suppressed,
  for the whole program (`-gnatp`) or for a region or a kind of check
  (`pragma Suppress`). Ayu does this for each proved check, automatically, and
  keeps the rest.
- **Liquid Haskell** adds refinement types to Haskell, checked by an SMT
  solver inside GHC as a plugin.

What Ayu adds is the combination: optional proof for each check, a concrete
counterexample when one fails, and the speed it earns, in a language meant
for ordinary application code.

## Made for agents to write and people to review

- **A familiar surface.** The syntax looks like Rust, Go and MoonBit, because
  models and people write familiar syntax correctly. There are no macros and
  no implicit conversions, and `ayu fmt` has no options: one obvious way.
- **Capabilities.** A function says what it may touch (`with Log`, `Net`),
  `ayu caps` lists them, and the Wasm module imports only those.
- **Typed holes** (`?name`) compile, and `ayu fill` has a model fill one until
  the contracts are proved.
- **`ayu diff HEAD`** proves that a change to a pure function keeps its
  behavior, or shows an input where it does not.
- **Concurrency** is Go-style (`spawn`, channels, no async), and
  `ayu test --explore 100` runs threads in 100 reproducible schedules.
- **Tracing without code.** The compiler places a trace point at every
  function and every `spawn`, so any program can be traced without changing its
  source: `ayu run --trace` writes a trace to open in Perfetto, and the standard
  OpenTelemetry variables (`OTEL_EXPORTER_OTLP_ENDPOINT`, ...) send its spans to
  a collector, following a request into the tasks it spawns. Argument values
  are not recorded, so a trace does not leak data. A run can also be recorded
  and replayed exactly (`ayu replay`).
- **Tools for agents.** `ayu check --json` gives errors with their spans, and
  `ayu mcp` serves checking, proving, testing, `diff` and `caps` to an agent.
  The specification is one file, so an agent can search it as a whole.

## What it is not

Pre-alpha. The syntax is provisional. The verifier proves what Z3 decides in
time, and loops need invariants. Leaving out proved checks trusts the
verifier: a bug in it could remove a check that was needed. Nothing should run
in production on it.

If the idea of proofs that pay for themselves interests you, the tour runs in
the browser: <https://ayu-lang.org/tour/01-hello.html>. The code is at
<https://github.com/azihsoyn/ayu-lang>, and if you want to follow where it
goes, a star there is the easiest way.

(There is another language called Ayu, which compiles to Luau. This is not
that one.)
