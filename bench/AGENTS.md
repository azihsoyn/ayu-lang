# For agents working on Ayu's speed

This page is for an agent that owns Ayu's performance: what the aim is, how to measure,
how a change is made and merged, and what was learnt the hard way. Read it together with
the repository's [AGENTS.md](../AGENTS.md); it adds to that page and changes none of it.
Where each benchmark stands, and what is planned, is in [ROADMAP.md](ROADMAP.md). What each
benchmark measures, and how to run them, is in [README.md](README.md).

## The aim

SPEC §1's second aim is speed in the class of Go and Rust. The yardstick is the fastest
native code: Rust, C, C++ and Zig. Matching those beats the other languages as a matter
of course, so comparing with more languages is not a goal in itself.

- **The milestone.** Every program of `bench/` within about 1.5x of Rust (ROADMAP.md).
- **Native parity is the direction.** Trying every route to native speed is fine: the
  compiler, the runtime, greent's Cranelift (below), or a build to native code.
- **The owner of the numbers.** This role keeps the "Performance" section of the
  repository's README.md and ROADMAP.md true. Update them when a change moves a row.

## What can be done without asking

- **Performance changes to the compiler and the runtime, small or large.** Start them
  without asking, but measure each one, and make one change per pull request.
- **Merging your own pull request,** under the rules of the repository's AGENTS.md
  ("Before a pull request is merged"): read the list of files, and merge only what CI
  ran. A performance change also states its numbers in the pull request, measured as
  below, and the tests it touches pass locally.
- **When in doubt, leave the pull request open** and go on to the next improvement. This
  covers a gain within the noise, a change of behaviour, or something no test holds.

What needs the user's go-ahead first:

- A change to the language, or a new public API in the prelude or `std` (its name and
  shape). Describe it, and wait for a clear yes; a tentative preference is not one.
- Anything decided against in SPEC §16. Also these, decided against for speed:
  - moving values in `send` and `recv` (no gain was measured, and it changed where a
    school throws);
  - generated code that the user would have to place by hand.

## Measuring

Read numbers that move less than the runs' spread as no change.

- **Run main and the branch in turn, interleaved,** not one after the other. Other agents
  share the machine, and its load moves the numbers by 10% or more. Note the load
  (`uptime`) with every number you report.
- **Medians of 9 or more runs:** `cargo run --release -p ayu-bench -- --runs 9 json_read`.
- **Comparing two compilers on the same modules:** `--save DIR` before the change, then
  `--compare DIR` after it (README.md, "Comparing two versions of the compiler").
- **A simple interleaving** is to keep the change as a patch:
  1. `git diff --no-ext-diff > change.patch`;
  2. alternate `git checkout src/...` and `git apply change.patch`;
  3. run the bench after each step.

  `git diff` goes through difftastic on some machines, so pass `--no-ext-diff` to get a
  patch.
- **Other languages:** `python3 bench/other/compare.py --runs 9 <names>` runs Rust, Go,
  MoonBit and Node, and checks that each returns Ayu's number. A toolchain that is
  missing is left out.
- **The bench's `rust` column is native code (LLVM).** To split a gap into "what Wasm
  costs" and "what Ayu's code costs", build the same Rust for `wasm32-wasip1` and run it
  on greent (`bench/other/rust`, the "On Wasmtime" table of `compare.py`).
- **The JSON files** (`json_twitter`, `json_citm`, `json_canada`, `json_github`) need
  `bench/data/fetch.sh` once. Without the files, the runner leaves those benchmarks out.

### Proofs change what is measured

A check that the verifier proved is left out of the compiled code only while the
package's `ayu.proofs` is current. Two things follow from that.

- **Proved checks stay in, and nothing says so.** Their `requires` and `ensures` stay in
  the module, and so does the variable that holds a function's result for its `ensures`.
  Such a function is not expanded in place where it is called. On a branch that changed
  `src/std` or the prelude, the package's proofs are stale.
- **So write them again locally before measuring std code.** Run
  `AYU_BLESS=1 cargo test --release --test std_proofs -- --ignored the_verifier_refutes_nothing_listed`
  with the pinned Z3 (`export AYU_SMT="$(tools/z3/install.sh)/z3"`). Measure, then
  `git checkout src/std`. Never commit `ayu.proofs`: CI writes it after the merge.

### Seeing the machine code

- **What Ayu emits:** `ayu build prog.ayu --target web --debug -o DIR` keeps the
  functions' names. Run `wasm-tools print DIR/*.wasm`, then count what is still a call,
  for example `grep -o 'call \$std/json[^ ]*' | sort | uniq -c`.
- **A module the greent command runs:**
  1. `ayu build prog.ayu --no-trace -o m.wasm` has no imports, but exports `main`
     rather than `_start`;
  2. add `(func $s (call $main) (drop)) (export "_start" (func $s))` to the text from
     `wasm-tools print`, and `wasm-tools parse` it back.
- **What Cranelift made:** set `GREENT_SAVE_CODE=out.elf` when running that module with
  greent's `greent` command, then `objdump -d --no-show-raw-insn --start-address=...` on
  the ELF. `objdump --syms` lists every function with its address.
- **`ayu run --profile`** used more than 2 GB of memory writing its profile, even for
  short runs (2026-12-15). Read the code as above instead.

## greent and Cranelift

Ayu runs on [greent](https://github.com/azihsoyn/greent-wasmtime), a patched Wasmtime
pinned by commit in `Cargo.toml` (`greent-wasmtime`, and `cranelift-codegen` at the same
`rev`). Every benchmark's `ayu run` column is greent's Wasmtime: for a program with one
thread, its `main` runs in one instance.

- **Changes to greent's Cranelift are approved,** but they are made by greent's own
  agent session, not from this repository. Send it a concrete request:
  - a small module that runs the hot loop alone, and the command that times it;
  - the Rust comparison, and how it was built;
  - the instructions in the hot loop you think Cranelift should not emit (from
    `GREENT_SAVE_CODE`).
- **What greent already patches in Cranelift** is under `patches/` in its repository:
  - a limit on loop-invariant code motion;
  - keeping a loop variable's next value at the loop's exit;
  - an x64 epilogue that drops one stack adjustment;
  - prefetch;
  - (in progress, 2026-12-15) jump threading of branches on constant booleans, worth
    5–6% on `json_read`.
- **Shared memory costs a little.** greent makes a module's memory an imported shared
  memory, which costs a few percent on loops that are mostly loads.
- **Bumping the pin is a change of its own:** one pull request, with the runtime tests
  run and the numbers compared.

## Working beside other agents

- **Keep the machine's load low,** as the repository's AGENTS.md says. Ayu work once
  crashed the laptop by running out of memory. A benchmark is a heavy command too, and so
  is a fan-out of sub-agents.
- **Before timing, or running Z3,** tell the agents working on the same machine, and tell
  them when you are done, so that their builds do not land in your numbers.
- **Never `git reset --soft origin/main`** (the repository's AGENTS.md says why). Never a
  bare `git stash` either, since the stash is shared by every worktree: set work aside
  with a WIP commit.
- **List the open pull requests before fixing something on `main`,** since another agent
  may already have.

## Lessons from changes that were made

- **Generated code must not nest per field.** `derive(Json)`'s first in-order reader
  nested one `match` per field, and that overflowed the compiler's stack on Linux CI
  (8 MB stack) for the structs with many fields: in `selfhost`, `fmt` and `lsp`. Generate
  flat code, such as one pass of a `while true` left by `break`.
- **A call is the cost in std's byte loops.** A function with a `Bytes` parameter was
  never expanded in place, so `byte(b, i)` cost a call and a reference counted in and
  out. Since #919, a small function that only reads an array or `Bytes` it is lent is
  expanded in place. A function with a loop is still a call (`std/json:skip`).
- **Measure before reaching for a bigger change.** An `Option` of a small struct costs
  about 1.5 ns more than an `Option[Int]` (20M iterations, 71 vs 41 ms). That was too
  little to be worth flattening it in the compiler.
- **Changes that measured nothing were dropped.** One was emitting `&&` and `||` of
  plain comparisons as `i32.and`/`i32.or` with no branch (2026-12-15). Cranelift's jump
  threading, in greent, is the place for that.
- **When a CI job fails,** read the failing test's name in the log (`gh run view ID
  --log-failed`). A `SIGABRT` with "has overflowed its stack" is the nesting above. A
  method-list error test fails whenever the prelude gains a method.

## Where things stand (2026-12-15)

JSON reading and writing is the current focus: SPEC §1, and the server JSON benchmark
that comes next. The numbers are from an arm64 laptop, with other work running on it.

| benchmark | ayu | rust (`serde_json`) | node (`JSON.parse`) |
| --- | ---: | ---: | ---: |
| `json_read` (orders into a derived struct) | 18.9 ms | 11.0 ms | 11.3 ms |
| `json_write` | 14.7 ms | 6.1 ms | 7.8 ms |
| `json_twitter` (into `json.Value`) | 71.5 ms | 30.8 ms | 33.4 ms |
| `json_canada` (almost all floats) | 96.4 ms | 33.6 ms | 47.0 ms |

On greent, `serde_json` built for Wasm reads in about 1.15x its native time, and writes
in about 1.6x. Most of Ayu's gap in reading is Ayu's own code.

These come next, in order:

1. **The tree of values:** `canada.json` went from 5x to 2.9x with the Eisel–Lemire
   conversion (#936) and reading on from the point (#937). At about 60 ns a number, most
   of what is left is building the `json.Value` tree (an `Array` per point), not the
   conversion. The 128-bit product could also be one `i64.mul_wide_u` on greent, though
   browsers do not have it yet.
2. **Expanding small functions with loops** (`skip`), and allocating less for each field
   of a derived reader.
3. **Writing**, where Wasm costs more than for reading.
4. **A simdjson-style structural scan with Wasm SIMD.** This is a large rewrite of
   std/json's reader, and approved.
5. **A server JSON benchmark** (POST of 100 and 10,000 orders) against Node, Go and Rust.
